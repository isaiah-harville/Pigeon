// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History keys, and what is derived from each.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::HistoryError;

const KEY_VERSION: u8 = 1;
const ENCODED_KEY_BYTES: usize = 1 + 16 + 8 + 32;
const SEAL_INFO: &[u8] = b"pigeon.history-seal-key.v1";
const NAME_INFO: &[u8] = b"pigeon.history-name-key.v1";
const INDEX_INFO: &[u8] = b"pigeon.history-index-key.v1";
const NONCE_BYTES: usize = 24;

/// Names a history key. Random, and shown to whoever stores the entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HistoryKeyId(pub [u8; 16]);

/// A key that opens every history entry sealed under it. It signs nothing,
/// opens no chat, and proves nothing to a peer, so it is the one key a host may
/// sync between a person's devices (ADR 0018).
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryKey {
    id: HistoryKeyId,
    created_at_ms: i64,
    secret: Zeroizing<[u8; 32]>,
}

impl HistoryKey {
    /// A random key that every device will write with instead of `newest`,
    /// also when that one was made by a clock ahead of this one.
    pub fn generate(newest: Option<&Self>, now_ms: i64) -> Result<Self, HistoryError> {
        Self::newer_than(newest.map(|key| key.created_at_ms), now_ms)
    }

    pub(crate) fn newer_than(newest_ms: Option<i64>, now_ms: i64) -> Result<Self, HistoryError> {
        let mut secret = Zeroizing::new([0; 32]);
        getrandom::getrandom(secret.as_mut()).map_err(|_| HistoryError::Entropy)?;
        Ok(Self {
            id: HistoryKeyId(random_id()?),
            created_at_ms: newest_ms.map_or(now_ms, |newest| now_ms.max(newest.saturating_add(1))),
            secret,
        })
    }

    pub fn id(&self) -> HistoryKeyId {
        self.id
    }

    pub fn created_at_ms(&self) -> i64 {
        self.created_at_ms
    }

    /// The same key, made no later than `now_ms`. A date from a backup must not
    /// keep every later key from being the newest.
    pub(super) fn made_by(self, now_ms: i64) -> Self {
        Self {
            created_at_ms: self.created_at_ms.min(now_ms),
            ..self
        }
    }

    /// The key itself, for a platform key store. Whoever gets these bytes can
    /// read the history sealed under it.
    pub fn to_secret_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(Vec::with_capacity(ENCODED_KEY_BYTES));
        bytes.push(KEY_VERSION);
        bytes.extend_from_slice(&self.id.0);
        bytes.extend_from_slice(&self.created_at_ms.to_be_bytes());
        bytes.extend_from_slice(self.secret.as_ref());
        bytes
    }

    /// Reads back [`HistoryKey::to_secret_bytes`].
    pub fn from_secret_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; ENCODED_KEY_BYTES] = bytes.try_into().ok()?;
        let (version, rest) = bytes.split_first()?;
        if *version != KEY_VERSION {
            return None;
        }
        Some(Self {
            id: HistoryKeyId(rest[..16].try_into().ok()?),
            created_at_ms: i64::from_be_bytes(rest[16..24].try_into().ok()?),
            secret: Zeroizing::new(rest[24..].try_into().ok()?),
        })
    }
}

impl std::fmt::Debug for HistoryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HistoryKey({})", hex::encode(self.id.0))
    }
}

/// The key every device writes with: the newest, and the lowest id of two
/// made in the same millisecond.
pub(crate) fn writer(keys: &[HistoryKey]) -> Option<&HistoryKey> {
    keys.iter()
        .max_by_key(|key| (key.created_at_ms, std::cmp::Reverse(key.id)))
}

/// What sealing, naming, and indexing entries under one key each use.
pub(crate) struct EntryKeys {
    pub(super) id: HistoryKeyId,
    seal: Zeroizing<[u8; 32]>,
    pub(super) name: Zeroizing<[u8; 32]>,
    index: Zeroizing<[u8; 32]>,
}

impl EntryKeys {
    pub(crate) fn of(key: &HistoryKey) -> Self {
        Self::derive(key.id, &key.secret)
    }

    /// The keys of the copy on this device, from the open vault.
    pub(crate) fn local(secret: &[u8; 32]) -> Self {
        Self::derive(HistoryKeyId([0; 16]), secret)
    }

    fn derive(id: HistoryKeyId, secret: &[u8; 32]) -> Self {
        let expand = |info| expand(secret, info);
        Self {
            id,
            seal: expand(SEAL_INFO),
            name: expand(NAME_INFO),
            index: expand(INDEX_INFO),
        }
    }

    /// A tag the local database can look rows up by. Without the key it says
    /// nothing about what it stands for.
    pub(crate) fn tag(&self, kind: &str, parts: &[&[u8]]) -> [u8; 16] {
        mac(&self.index, kind.as_bytes(), parts)
    }

    pub(super) fn encrypt(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, HistoryError> {
        let mut nonce = [0; NONCE_BYTES];
        getrandom::getrandom(&mut nonce).map_err(|_| HistoryError::Entropy)?;
        let sealed = XChaCha20Poly1305::new(self.seal.as_ref().into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| HistoryError::TooLarge)?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    /// `None` unless this key sealed exactly these bytes with this `aad`.
    pub(super) fn decrypt(&self, aad: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (nonce, msg) = sealed.split_at_checked(NONCE_BYTES)?;
        XChaCha20Poly1305::new(self.seal.as_ref().into())
            .decrypt(XNonce::from_slice(nonce), Payload { msg, aad })
            .ok()
            .map(Zeroizing::new)
    }
}

/// HKDF-SHA-256 with no salt. Each use of `secret` has an `info` of its own.
pub(super) fn expand(secret: &[u8; 32], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(None, secret)
        .expand(info, key.as_mut())
        .expect("32 bytes is a valid HKDF length");
    key
}

/// The first 16 bytes of HMAC-SHA-256 over `label` and each length-prefixed
/// part.
pub(super) fn mac(key: &[u8; 32], label: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC takes any key length");
    for part in std::iter::once(&label).chain(parts) {
        mac.update(&(part.len() as u32).to_be_bytes());
        mac.update(part);
    }
    let mut tag = [0; 16];
    tag.copy_from_slice(&mac.finalize().into_bytes()[..16]);
    tag
}

pub(crate) fn random_id() -> Result<[u8; 16], HistoryError> {
    let mut id = [0; 16];
    getrandom::getrandom(&mut id).map_err(|_| HistoryError::Entropy)?;
    Ok(id)
}
