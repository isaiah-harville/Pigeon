// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The recovery key: what the user writes down.

use std::sync::LazyLock;

use data_encoding::{Encoding, Specification};
use pigeon_core::BackupKeypair;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::RecoveryError;
use super::setup::Setup;
use crate::history::HistoryError;
use crate::history::key::expand;

const KEM_SEED_INFO: &[u8] = b"pigeon.recovery-kem-seed.v1";
const MAC_KEY_INFO: &[u8] = b"pigeon.recovery-mac-key.v1";
const ID_INFO: &[u8] = b"pigeon.recovery-id.v1";
const CHECK_DOMAIN: &[u8] = b"pigeon.recovery-key-check.v1";
const KEY_BYTES: usize = 32;
const CHECK_BYTES: usize = 3;
const CHARACTERS: usize = 56;
const GROUP: usize = 4;

/// Crockford's base32, which reads O as 0, and I and L as 1.
static BASE32: LazyLock<Encoding> = LazyLock::new(|| {
    let mut base32 = Specification::new();
    base32.symbols.push_str("0123456789ABCDEFGHJKMNPQRSTVWXYZ");
    base32
        .translate
        .from
        .push_str("abcdefghjkmnpqrstvwxyzOoIiLl");
    base32.translate.to.push_str("ABCDEFGHJKMNPQRSTVWXYZ001111");
    base32.encoding().expect("a valid base32 alphabet")
});

/// Opens the backup of a person who lost every device. The client makes it,
/// shows it once, and keeps only what [`Setup`] holds. It is wiped from memory
/// when dropped, and it is never logged or stored.
pub struct RecoveryKey(Zeroizing<[u8; KEY_BYTES]>);

impl RecoveryKey {
    pub(super) fn generate() -> Result<Self, HistoryError> {
        let mut secret = Zeroizing::new([0; KEY_BYTES]);
        getrandom::getrandom(secret.as_mut()).map_err(|_| HistoryError::Entropy)?;
        Ok(Self(secret))
    }

    /// 56 characters in groups of four, for the user to write down. Three of
    /// the 35 bytes find typing mistakes.
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new([0; KEY_BYTES + CHECK_BYTES]);
        bytes[..KEY_BYTES].copy_from_slice(self.0.as_ref());
        bytes[KEY_BYTES..].copy_from_slice(&self.check());
        let mut characters = Zeroizing::new([0; CHARACTERS]);
        BASE32.encode_mut(bytes.as_ref(), characters.as_mut());
        let mut text = Zeroizing::new(String::with_capacity(CHARACTERS + CHARACTERS / GROUP));
        for (at, character) in characters.iter().enumerate() {
            if at > 0 && at % GROUP == 0 {
                text.push(' ');
            }
            text.push(char::from(*character));
        }
        text
    }

    /// Reads what the user typed. Letter case, spaces, and dashes do not count.
    pub fn parse(text: &str) -> Result<Self, RecoveryError> {
        let mut characters = Zeroizing::new([0; CHARACTERS]);
        let mut count = 0;
        for character in text.chars().filter(|character| !is_separator(*character)) {
            let byte = u8::try_from(character).unwrap_or(0);
            if !byte.is_ascii_alphanumeric() || byte.eq_ignore_ascii_case(&b'U') {
                let group = count / GROUP + 1;
                return Err(RecoveryError::WrongCharacter { character, group });
            }
            if let Some(place) = characters.get_mut(count) {
                *place = byte;
            }
            count += 1;
        }
        if count != CHARACTERS {
            return Err(RecoveryError::WrongLength { characters: count });
        }
        let mut bytes = Zeroizing::new([0; KEY_BYTES + CHECK_BYTES]);
        BASE32
            .decode_mut(characters.as_ref(), bytes.as_mut())
            .map_err(|_| RecoveryError::Mistyped)?;
        let mut secret = Zeroizing::new([0; KEY_BYTES]);
        secret.copy_from_slice(&bytes[..KEY_BYTES]);
        let key = Self(secret);
        if key.check() != bytes[KEY_BYTES..] {
            return Err(RecoveryError::Mistyped);
        }
        Ok(key)
    }

    fn check(&self) -> [u8; CHECK_BYTES] {
        let mut hash = Sha256::new();
        hash.update(CHECK_DOMAIN);
        hash.update(self.0.as_ref());
        let mut check = [0; CHECK_BYTES];
        check.copy_from_slice(&hash.finalize()[..CHECK_BYTES]);
        check
    }

    pub(super) fn keypair(&self) -> Result<BackupKeypair, HistoryError> {
        BackupKeypair::from_seed(expand(&self.0, KEM_SEED_INFO))
            .map_err(|_| HistoryError::Corrupt("a recovery key"))
    }

    /// What a device keeps of this key. Each part is derived apart, because
    /// HPKE's input must be used for nothing else.
    pub(in crate::history) fn setup(&self, made_at_ms: i64) -> Result<Setup, HistoryError> {
        let mut id = [0; 16];
        id.copy_from_slice(&expand(&self.0, ID_INFO)[..16]);
        Ok(Setup {
            id,
            made_at_ms,
            mac_key: expand(&self.0, MAC_KEY_INFO),
            public_key: self.keypair()?.public_key().to_vec(),
        })
    }
}

/// A phone's keyboard can turn a hyphen into a longer dash.
fn is_separator(character: char) -> bool {
    character.is_whitespace() || matches!(character, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey(..)")
    }
}
