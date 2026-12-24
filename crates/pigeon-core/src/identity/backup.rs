//! Sealing history keys to a recovery key (ADR 0018): the same one-shot HPKE
//! as invite mailboxes, under its own info string.

use zeroize::Zeroizing;

use super::group::hpke::{KEM_PUBLIC_KEY_BYTES, KemInbox, seal};
use crate::Error;

/// The size of the public key [`seal_to_backup`] takes, in bytes.
pub const BACKUP_PUBLIC_KEY_BYTES: usize = KEM_PUBLIC_KEY_BYTES;
const HISTORY_KEY_INFO: &[u8] = b"pigeon.history-key.v1";
/// More than all history keys a person ever makes, and what they are sealed in.
const MAX_SEALED_BYTES: usize = 512 * 1024;

/// The ML-KEM-768 key pair of a recovery key, by HPKE's `DeriveKeyPair`.
pub struct BackupKeypair(KemInbox);

impl BackupKeypair {
    /// `seed` must be used for nothing else (RFC 9180, section 9.2.3).
    pub fn from_seed(seed: Zeroizing<[u8; 32]>) -> Result<Self, Error> {
        KemInbox::from_seed(seed).map(Self)
    }

    pub fn public_key(&self) -> &[u8] {
        self.0.public_key()
    }

    /// Opens what [`seal_to_backup`] sealed to this key with the same `aad`.
    pub fn open(&self, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.0
            .open(HISTORY_KEY_INFO, aad, sealed, MAX_SEALED_BYTES)
            .map(Zeroizing::new)
    }
}

/// Encrypts history keys so that only the recovery key opens them. It does not
/// say who sealed them.
pub fn seal_to_backup(public_key: &[u8], aad: &[u8], keys: &[u8]) -> Result<Vec<u8>, Error> {
    seal(public_key, HISTORY_KEY_INFO, aad, keys, MAX_SEALED_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(seed: u8) -> BackupKeypair {
        BackupKeypair::from_seed(Zeroizing::new([seed; 32])).unwrap()
    }

    #[test]
    fn only_the_same_recovery_key_opens_the_sealed_keys() {
        let sealed = seal_to_backup(pair(1).public_key(), b"aad", b"keys").unwrap();
        assert_eq!(pair(1).open(b"aad", &sealed).unwrap().as_slice(), b"keys");
        assert!(pair(2).open(b"aad", &sealed).is_err());
        assert!(pair(1).open(b"other", &sealed).is_err());
    }

    #[test]
    fn a_public_key_of_another_size_is_refused() {
        assert!(seal_to_backup(&[1; 32], b"aad", b"keys").is_err());
    }
}
