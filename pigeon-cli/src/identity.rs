// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The terminal client's long-term identity and its sealed checkpoint store.
//!
//! The ML-DSA-65 root key is Pigeon's identity: its digest is the member id,
//! it signs the MLS leaf key, and it signs relay mailbox challenges. A second
//! ML-DSA-65 key signs MLS messages in 1:1 chats. Both live only inside the
//! passphrase-sealed vault and are handed to `pigeon-core` through the same
//! `SecureIdentity` boundary the iOS Keychain implements, so core never sees
//! a seed.

use std::sync::Arc;

use pigeon_core::{
    IdentityError, IdentityPurpose, SealedCheckpoint, SecureIdentity, Signature, SigningKeypair,
    SigningPublicKey, StateStore, StorageError,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::vault::{Vault, VaultError};

const IDENTITY_LABEL: &str = "identity.mldsa65";
const MLS_IDENTITY_LABEL: &str = "identity.mls.mldsa65";
const CLASSICAL_IDENTITY_LABEL: &str = "identity";
const CHECKPOINT_LABEL: &str = "checkpoint";

#[derive(Clone)]
pub struct CliIdentity {
    key: Arc<SigningKeypair>,
    mls: Arc<SigningKeypair>,
}

impl std::fmt::Debug for CliIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CliIdentity")
            .field("public", &hex::encode(self.public()))
            .finish()
    }
}

impl CliIdentity {
    /// Generates a fresh identity and seals it. Never overwrites an existing one.
    pub fn create(vault: &Vault) -> Result<Self, VaultError> {
        if vault.load(IDENTITY_LABEL)?.is_some() || vault.load(CLASSICAL_IDENTITY_LABEL)?.is_some()
        {
            return Err(VaultError::AlreadyExists);
        }
        let root = fresh_key(vault, IDENTITY_LABEL)?;
        let mls = fresh_key(vault, MLS_IDENTITY_LABEL)?;
        Ok(Self {
            key: Arc::new(root),
            mls: Arc::new(mls),
        })
    }

    /// Unseals the identity; this is also the vault's passphrase check. A
    /// vault that holds only a classical Ed25519 identity is refused, never
    /// reinterpreted. A vault created before 1:1 chats ran on MLS gets its
    /// MLS key here.
    pub fn load(vault: &Vault) -> Result<Self, VaultError> {
        let Some(root) = stored_key(vault, IDENTITY_LABEL)? else {
            return Err(match vault.load(CLASSICAL_IDENTITY_LABEL)? {
                Some(_) => VaultError::ClassicalIdentity,
                None => VaultError::NotInitialized,
            });
        };
        let mls = match stored_key(vault, MLS_IDENTITY_LABEL)? {
            Some(mls) => mls,
            None => fresh_key(vault, MLS_IDENTITY_LABEL)?,
        };
        Ok(Self {
            key: Arc::new(root),
            mls: Arc::new(mls),
        })
    }

    pub fn public(&self) -> SigningPublicKey {
        self.key.public_key()
    }

    pub fn sign(&self, message: &[u8]) -> Signature {
        self.key.sign(message)
    }

    pub fn sign_mailbox_challenge(&self, nonce: &[u8; 32]) -> Signature {
        self.key.sign_mailbox_challenge(nonce)
    }
}

fn fresh_key(vault: &Vault, label: &str) -> Result<SigningKeypair, VaultError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(seed.as_mut()).map_err(|_| VaultError::Kdf)?;
    vault.store(label, seed.as_ref())?;
    Ok(SigningKeypair::from_seed(&seed))
}

fn stored_key(vault: &Vault, label: &str) -> Result<Option<SigningKeypair>, VaultError> {
    let Some(seed) = vault.load(label)? else {
        return Ok(None);
    };
    let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
        seed.as_slice()
            .try_into()
            .map_err(|_| VaultError::Corrupt("identity seed length"))?,
    );
    Ok(Some(SigningKeypair::from_seed(&seed)))
}

/// The root key serves the root and relay purposes and the MLS key the MLS
/// purpose, matching the iOS `CoreIdentityProvider`. Group-scoped keys are not
/// provisioned: the terminal client does direct messaging only, so group
/// operations fail closed.
impl SecureIdentity for CliIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(self.public()),
            IdentityPurpose::Mls => Ok(self.mls.public_key()),
            _ => Err(IdentityError::Unavailable),
        }
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(CliIdentity::sign(self, message)),
            IdentityPurpose::Mls => Ok(self.mls.sign(message)),
            _ => Err(IdentityError::Unavailable),
        }
    }
}

/// Seals the core checkpoint (MLS chats, pending effects) in the
/// vault. `replace` returns only after the new generation is durable.
pub struct SealedCheckpointStore {
    vault: Arc<Vault>,
}

impl SealedCheckpointStore {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault }
    }

    fn read(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        let Some(plain) = self
            .vault
            .load(CHECKPOINT_LABEL)
            .map_err(|_| StorageError::Unavailable)?
        else {
            return Ok(None);
        };
        if plain.len() < 8 + 32 {
            return Err(StorageError::Corrupt);
        }
        let generation = u64::from_be_bytes(plain[..8].try_into().unwrap());
        let sha256: [u8; 32] = plain[8..40].try_into().unwrap();
        let bytes = plain[40..].to_vec();
        if Sha256::digest(&bytes).as_slice() != sha256 {
            return Err(StorageError::Corrupt);
        }
        Ok(Some(SealedCheckpoint {
            generation,
            bytes,
            sha256,
        }))
    }
}

impl StateStore for SealedCheckpointStore {
    fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        self.read()
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: SealedCheckpoint,
    ) -> Result<(), StorageError> {
        let current = self.read()?.map_or(0, |checkpoint| checkpoint.generation);
        if current != expected_generation {
            return Err(StorageError::Conflict);
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(40 + next.bytes.len()));
        plain.extend_from_slice(&next.generation.to_be_bytes());
        plain.extend_from_slice(&next.sha256);
        plain.extend_from_slice(&next.bytes);
        self.vault
            .store(CHECKPOINT_LABEL, &plain)
            .map_err(|_| StorageError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::TEST_COST;

    #[test]
    fn identity_persists_and_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let keys = |identity: &CliIdentity| {
            (
                identity.ensure_public_key(IdentityPurpose::Root).unwrap(),
                identity.ensure_public_key(IdentityPurpose::Mls).unwrap(),
            )
        };
        let created = {
            let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
            let identity = CliIdentity::create(&vault).unwrap();
            assert!(matches!(
                CliIdentity::create(&vault),
                Err(VaultError::AlreadyExists)
            ));
            keys(&identity)
        };
        assert_ne!(created.0, created.1, "the MLS key is not the root key");
        let vault = Vault::open(dir.path(), "pw").unwrap();
        assert_eq!(keys(&CliIdentity::load(&vault).unwrap()), created);
    }

    #[test]
    fn classical_identity_vault_is_refused_not_reinterpreted() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
        vault.store(CLASSICAL_IDENTITY_LABEL, &[7; 32]).unwrap();
        assert!(matches!(
            CliIdentity::load(&vault),
            Err(VaultError::ClassicalIdentity)
        ));
        assert!(matches!(
            CliIdentity::create(&vault),
            Err(VaultError::AlreadyExists)
        ));
    }

    #[test]
    fn checkpoint_store_enforces_generations_and_integrity() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
        let mut store = SealedCheckpointStore::new(vault);
        assert!(store.load().unwrap().is_none());
        let bytes = b"state".to_vec();
        let checkpoint = SealedCheckpoint {
            generation: 1,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        };
        assert_eq!(
            store.replace(5, checkpoint.clone()),
            Err(StorageError::Conflict)
        );
        store.replace(0, checkpoint.clone()).unwrap();
        assert_eq!(store.load().unwrap().unwrap().generation, 1);
        assert_eq!(store.replace(0, checkpoint), Err(StorageError::Conflict));
    }
}
