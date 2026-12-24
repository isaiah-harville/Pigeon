// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a device keeps of a recovery key, and the copies it seals with it.
//!
//! A copy holds one device's history keys, sealed to the recovery key's
//! ML-KEM-768 public key. HPKE does not say who sealed something, so a MAC
//! under a second key from the same recovery key covers all of it. Matrix
//! proposes the same for its backups (MSC4048).

use hmac::{Hmac, Mac};
use pigeon_core::{BACKUP_PUBLIC_KEY_BYTES, seal_to_backup};
use prost::Message;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{RecoveryError, RecoveryKey};
use crate::history::HistoryError;
use crate::history::key::HistoryKey;

const COPY_DOMAIN: &[u8] = b"pigeon.recovery-copy.v1";
const COPY_VERSION: u32 = 1;
const MAX_COPY_BYTES: usize = 1024 * 1024;
/// Far more than a person's devices ever make, and few enough for one copy.
pub(super) const MAX_RESTORED_KEYS: usize = 4096;
/// Follows the version of a history key, so a client that knows only those
/// takes a setup in the shared key store for a key it cannot read.
const SETUP_VERSION: u8 = 2;
const SETUP_BYTES: usize = 1 + 16 + 8 + 32 + BACKUP_PUBLIC_KEY_BYTES;

/// One device's sealed history keys, or a notice that a recovery key was
/// closed. A store sees which copies belong to one recovery key and when each
/// was written, but no key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCopy {
    pub name: [u8; 16],
    pub bytes: Vec<u8>,
}

impl RecoveryCopy {
    /// Whether it says that it holds keys, unlike a notice.
    pub(in crate::history) fn is_backup(&self) -> bool {
        decode(self).is_some_and(|(_, body)| body.closed().is_none())
    }
}

/// Why nobody seals to a recovery key any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Closed {
    Replaced,
    TurnedOff,
}

impl Closed {
    pub(super) fn to_wire(self) -> u32 {
        match self {
            Self::Replaced => 1,
            Self::TurnedOff => 2,
        }
    }

    pub(super) fn from_wire(closed: u32) -> Option<Self> {
        match closed {
            1 => Some(Self::Replaced),
            2 => Some(Self::TurnedOff),
            _ => None,
        }
    }
}

/// When the user deleted all history, and the id of that deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WipeMark {
    pub(in crate::history) id: [u8; 16],
    pub(super) at_ms: i64,
}

/// The public half of a recovery key and the key that marks copies as this
/// person's. Neither opens anything.
#[derive(Clone, PartialEq, Eq)]
pub struct Setup {
    pub(super) id: [u8; 16],
    pub(super) made_at_ms: i64,
    pub(super) mac_key: Zeroizing<[u8; 32]>,
    pub(super) public_key: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
struct WireCopy {
    #[prost(bytes = "vec", tag = "1")]
    body: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    tag: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct Body {
    #[prost(uint32, tag = "1")]
    version: u32,
    #[prost(bytes = "vec", tag = "2")]
    recovery_id: Vec<u8>,
    /// Which device's copy it is, or empty in a notice.
    #[prost(bytes = "vec", tag = "3")]
    slot: Vec<u8>,
    /// Up to when everything was backed up, or when the key was closed.
    #[prost(int64, tag = "4")]
    pub(super) at_ms: i64,
    #[prost(uint32, tag = "5")]
    closed: u32,
    #[prost(bytes = "vec", tag = "6")]
    keys: Vec<u8>,
    #[prost(bytes = "vec", tag = "7")]
    wipe_id: Vec<u8>,
    #[prost(int64, tag = "8")]
    wiped_at_ms: i64,
    /// When the recovery key was made, for a device that is given only the key.
    #[prost(int64, tag = "9")]
    made_at_ms: i64,
}

#[derive(Clone, PartialEq, Message)]
struct WireKeys {
    #[prost(bytes = "vec", repeated, tag = "1")]
    keys: Vec<Vec<u8>>,
}

impl Body {
    pub(super) fn closed(&self) -> Option<Closed> {
        Closed::from_wire(self.closed)
    }

    pub(super) fn wipe(&self) -> Option<WipeMark> {
        Some(WipeMark {
            id: self.wipe_id.as_slice().try_into().ok()?,
            at_ms: self.wiped_at_ms,
        })
    }
}

impl Setup {
    pub(super) fn seal_copy(
        &self,
        slot: [u8; 16],
        at_ms: i64,
        keys: &[HistoryKey],
        wipe: Option<WipeMark>,
    ) -> Result<RecoveryCopy, HistoryError> {
        let mut wire = WireKeys {
            keys: keys
                .iter()
                .map(|key| key.to_secret_bytes().to_vec())
                .collect(),
        };
        let plaintext = Zeroizing::new(wire.encode_to_vec());
        wire.keys.iter_mut().for_each(zeroize::Zeroize::zeroize);
        let sealed = seal_to_backup(&self.public_key, &self.associated_data(&slot), &plaintext)
            .map_err(|_| HistoryError::TooLarge)?;
        Ok(self.sealed(
            slot,
            &Body {
                version: COPY_VERSION,
                recovery_id: self.id.to_vec(),
                slot: slot.to_vec(),
                at_ms,
                closed: 0,
                keys: sealed,
                wipe_id: wipe.map_or_else(Vec::new, |wipe| wipe.id.to_vec()),
                wiped_at_ms: wipe.map_or(0, |wipe| wipe.at_ms),
                made_at_ms: self.made_at_ms,
            },
        ))
    }

    /// Tells the person's other devices, and whoever still has the key, that
    /// it is closed. Only a device that had the key can say so.
    pub(super) fn seal_notice(&self, closed: Closed, at_ms: i64) -> RecoveryCopy {
        let body = Body {
            version: COPY_VERSION,
            recovery_id: self.id.to_vec(),
            at_ms,
            closed: closed.to_wire(),
            ..Body::default()
        };
        self.sealed(self.id, &body)
    }

    fn sealed(&self, name: [u8; 16], body: &Body) -> RecoveryCopy {
        let body = body.encode_to_vec();
        let tag = self.mac(&body).finalize().into_bytes().to_vec();
        RecoveryCopy {
            name,
            bytes: WireCopy { body, tag }.encode_to_vec(),
        }
    }

    fn mac(&self, body: &[u8]) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(self.mac_key.as_ref())
            .expect("HMAC takes any key length");
        mac.update(COPY_DOMAIN);
        mac.update(body);
        mac
    }

    fn associated_data(&self, slot: &[u8]) -> Vec<u8> {
        [&self.id, slot].concat()
    }

    /// The copy, if a holder of this recovery key made it.
    pub(super) fn read(&self, copy: &RecoveryCopy) -> Option<Body> {
        let (wire, body) = decode(copy)?;
        self.mac(&wire.body).verify_slice(&wire.tag).ok()?;
        (body.version == COPY_VERSION && body.recovery_id == self.id).then_some(body)
    }

    /// Whether, why, and when this recovery key was closed.
    pub(super) fn notice(&self, copies: &[RecoveryCopy]) -> Option<(Closed, i64)> {
        copies
            .iter()
            .filter_map(|copy| self.read(copy))
            .find_map(|body| Some((body.closed()?, body.at_ms)))
    }

    /// Whether the store files the copy under this recovery key. Anyone can
    /// claim that.
    pub(super) fn is_claimed_by(&self, copy: &RecoveryCopy) -> bool {
        decode(copy).is_some_and(|(_, body)| body.recovery_id == self.id)
    }

    /// For the key store that the person's devices share.
    pub fn to_secret_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(SETUP_BYTES));
        bytes.push(SETUP_VERSION);
        bytes.extend_from_slice(&self.id);
        bytes.extend_from_slice(&self.made_at_ms.to_be_bytes());
        bytes.extend_from_slice(self.mac_key.as_ref());
        bytes.extend_from_slice(&self.public_key);
        bytes
    }

    /// Reads back [`Setup::to_secret_bytes`].
    pub fn from_secret_bytes(bytes: &[u8]) -> Option<Self> {
        let (version, rest) = bytes.split_first()?;
        if *version != SETUP_VERSION || bytes.len() != SETUP_BYTES {
            return None;
        }
        Some(Self {
            id: rest[..16].try_into().ok()?,
            made_at_ms: i64::from_be_bytes(rest[16..24].try_into().ok()?),
            mac_key: Zeroizing::new(rest[24..56].try_into().ok()?),
            public_key: rest[56..].to_vec(),
        })
    }

    pub fn id(&self) -> [u8; 16] {
        self.id
    }
}

impl std::fmt::Debug for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Setup({})", hex::encode(self.id))
    }
}

/// Not checked yet.
fn decode(copy: &RecoveryCopy) -> Option<(WireCopy, Body)> {
    if copy.bytes.len() > MAX_COPY_BYTES {
        return None;
    }
    let wire = WireCopy::decode(copy.bytes.as_slice()).ok()?;
    let body = Body::decode(wire.body.as_slice()).ok()?;
    Some((wire, body))
}

/// A backup that a recovery key opened.
pub(super) struct Opened {
    pub(super) setup: Setup,
    pub(super) keys: Vec<HistoryKey>,
    /// Up to when the device that wrote last had backed up everything.
    pub(super) backed_up_at_ms: Option<i64>,
}

pub(super) fn closed_error((closed, at_ms): (Closed, i64)) -> RecoveryError {
    match closed {
        Closed::Replaced => RecoveryError::Replaced { at_ms },
        Closed::TurnedOff => RecoveryError::TurnedOff { at_ms },
    }
}

/// Opens every device's copy, and says what is wrong when none opens.
pub(super) fn open(
    key: &RecoveryKey,
    copies: &[RecoveryCopy],
    now_ms: i64,
) -> Result<Opened, HistoryError> {
    let mut setup = key.setup(0)?;
    if let Some(notice) = setup.notice(copies) {
        return Err(closed_error(notice).into());
    }
    let keypair = key.keypair()?;
    let mut keys: Vec<HistoryKey> = Vec::new();
    let mut finished = 0;
    let mut made_at_ms = 0;
    for body in copies.iter().filter_map(|copy| setup.read(copy)) {
        let opened = keypair.open(&setup.associated_data(&body.slot), &body.keys);
        let Some(mut wire) = opened
            .ok()
            .and_then(|plaintext| WireKeys::decode(plaintext.as_slice()).ok())
        else {
            continue;
        };
        for secret in &mut wire.keys {
            let history_key = HistoryKey::from_secret_bytes(secret);
            zeroize::Zeroize::zeroize(secret);
            if keys.len() == MAX_RESTORED_KEYS {
                continue;
            }
            keys.extend(history_key.filter(|new| keys.iter().all(|key| key.id() != new.id())));
        }
        finished = finished.max(body.at_ms.min(now_ms));
        made_at_ms = made_at_ms.max(body.made_at_ms.min(now_ms));
    }
    if keys.is_empty() {
        return Err(if copies.iter().any(|copy| setup.is_claimed_by(copy)) {
            RecoveryError::Damaged
        } else if copies.iter().any(|copy| decode(copy).is_some()) {
            RecoveryError::WrongKey
        } else {
            RecoveryError::NoBackup
        }
        .into());
    }
    setup.made_at_ms = made_at_ms;
    Ok(Opened {
        setup,
        keys,
        backed_up_at_ms: (finished > 0).then_some(finished),
    })
}
