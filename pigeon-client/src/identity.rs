// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The terminal client's long-term identity and its sealed checkpoint store.
//!
//! The ML-DSA-65 root key is Pigeon's identity: its digest is the member id,
//! it signs the MLS leaf key, and it signs relay mailbox challenges. A second
//! ML-DSA-65 key signs MLS messages in 1:1 chats, and each group gets its own
//! relay capability and recovery keys, made on first use. All of them live
//! only inside the passphrase-sealed vault and are handed to `pigeon-core` through the same
//! `SecureIdentity` boundary the iOS Keychain implements, so core never sees
//! a seed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pigeon_core::{
    IdentityError, IdentityPurpose, SealedCheckpoint, SecureIdentity, Signature, SigningKeypair,
    SigningPublicKey, StateStore, StorageError,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::vault::{Vault, VaultError};

pub(crate) const IDENTITY_LABEL: &str = "identity.mldsa65";
pub(crate) const MLS_IDENTITY_LABEL: &str = "identity.mls.mldsa65";
const CHECKPOINT_LABEL: &str = "checkpoint";

#[derive(Clone)]
pub struct CliIdentity {
    key: Arc<SigningKeypair>,
    mls: Arc<SigningKeypair>,
    vault: Arc<Vault>,
    /// Group-scoped keys loaded or made so far, by vault label.
    scoped: Arc<Mutex<HashMap<String, Arc<SigningKeypair>>>>,
}

impl std::fmt::Debug for CliIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CliIdentity")
            .field("public", &hex::encode(self.public()))
            .finish()
    }
}

impl CliIdentity {
    /// Generates a fresh identity and seals it, the root key last: a vault
    /// that holds the root key holds everything else. Never overwrites an
    /// existing one.
    pub fn create(vault: &Arc<Vault>) -> Result<Self, VaultError> {
        if Self::exists(vault)? {
            return Err(VaultError::AlreadyExists);
        }
        let mls = fresh_key(vault, MLS_IDENTITY_LABEL)?;
        let root = fresh_key(vault, IDENTITY_LABEL)?;
        Ok(Self::assemble(root, mls, vault))
    }

    pub(crate) fn exists(vault: &Vault) -> Result<bool, VaultError> {
        Ok(vault.load(IDENTITY_LABEL)?.is_some())
    }

    /// Unseals the identity; this is also the vault's passphrase check.
    pub fn load(vault: &Arc<Vault>) -> Result<Self, VaultError> {
        let root = stored_key(vault, IDENTITY_LABEL)?.ok_or(VaultError::NotInitialized)?;
        let mls = stored_key(vault, MLS_IDENTITY_LABEL)?
            .ok_or(VaultError::Corrupt("the MLS signing key is missing"))?;
        Ok(Self::assemble(root, mls, vault))
    }

    fn assemble(root: SigningKeypair, mls: SigningKeypair, vault: &Arc<Vault>) -> Self {
        Self {
            key: Arc::new(root),
            mls: Arc::new(mls),
            vault: vault.clone(),
            scoped: Arc::default(),
        }
    }

    /// A group's capability or recovery key: the sealed one, or a new one
    /// sealed before it is first used. Matches the app's per-group Keychain
    /// keys in `CoreIdentityProvider`.
    fn scoped_key(&self, purpose: IdentityPurpose) -> Result<Arc<SigningKeypair>, IdentityError> {
        let (group_id, suffix) = match purpose {
            IdentityPurpose::GroupCapability(group_id) => (group_id, "capability"),
            IdentityPurpose::GroupRecovery(group_id) => (group_id, "recovery"),
            _ => return Err(IdentityError::Unavailable),
        };
        let label = format!("identity.group.{}.{suffix}.mldsa65", hex::encode(group_id));
        let mut scoped = self.scoped.lock().unwrap();
        if let Some(key) = scoped.get(&label) {
            return Ok(key.clone());
        }
        let key = match stored_key(&self.vault, &label) {
            Ok(Some(key)) => key,
            Ok(None) => fresh_key(&self.vault, &label).map_err(|_| IdentityError::Unavailable)?,
            Err(_) => return Err(IdentityError::Unavailable),
        };
        let key = Arc::new(key);
        scoped.insert(label, key.clone());
        Ok(key)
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

    /// The root key's seed, unsealed from the vault.
    pub fn root_seed(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        stored_seed(&self.vault, IDENTITY_LABEL)?.ok_or(VaultError::NotInitialized)
    }
}

fn fresh_key(vault: &Vault, label: &str) -> Result<SigningKeypair, VaultError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(seed.as_mut()).map_err(|_| VaultError::Kdf)?;
    vault.store(label, seed.as_ref())?;
    Ok(SigningKeypair::from_seed(&seed))
}

fn stored_key(vault: &Vault, label: &str) -> Result<Option<SigningKeypair>, VaultError> {
    Ok(stored_seed(vault, label)?.map(|seed| SigningKeypair::from_seed(&seed)))
}

fn stored_seed(vault: &Vault, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, VaultError> {
    let Some(seed) = vault.load(label)? else {
        return Ok(None);
    };
    let seed = seed
        .as_slice()
        .try_into()
        .map_err(|_| VaultError::Corrupt("identity seed length"))?;
    Ok(Some(Zeroizing::new(seed)))
}

/// The root key serves the root and relay purposes, the MLS key the MLS
/// purpose, and each group its own capability and recovery keys, matching the
/// iOS `CoreIdentityProvider`.
impl SecureIdentity for CliIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(self.public()),
            IdentityPurpose::Mls => Ok(self.mls.public_key()),
            scoped => Ok(self.scoped_key(scoped)?.public_key()),
        }
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(CliIdentity::sign(self, message)),
            IdentityPurpose::Mls => Ok(self.mls.sign(message)),
            scoped => Ok(self.scoped_key(scoped)?.sign(message)),
        }
    }
}

/// Seals the core checkpoint (MLS chats, pending effects) in the
/// vault. `replace` returns only after the new generation is durable.
pub struct SealedCheckpointStore {
    vault: Arc<Vault>,
    /// The generation this store last wrote. The vault's lock and the one
    /// `Client` that owns this store make it the checkpoint's only writer, so
    /// `replace` checks its expected generation against this instead of
    /// unsealing the whole previous checkpoint. Any failure clears it, and
    /// the next `replace` reads the vault again.
    written: Option<u64>,
}

impl SealedCheckpointStore {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self {
            vault,
            written: None,
        }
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
        let current = match self.written.take() {
            Some(generation) => generation,
            None => self.read()?.map_or(0, |checkpoint| checkpoint.generation),
        };
        if current != expected_generation {
            return Err(StorageError::Conflict);
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(40 + next.bytes.len()));
        plain.extend_from_slice(&next.generation.to_be_bytes());
        plain.extend_from_slice(&next.sha256);
        plain.extend_from_slice(&next.bytes);
        self.vault
            .store(CHECKPOINT_LABEL, &plain)
            .map_err(|_| StorageError::Unavailable)?;
        self.written = Some(next.generation);
        Ok(())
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
            let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
            let identity = CliIdentity::create(&vault).unwrap();
            assert!(matches!(
                CliIdentity::create(&vault),
                Err(VaultError::AlreadyExists)
            ));
            keys(&identity)
        };
        assert_ne!(created.0, created.1, "the MLS key is not the root key");
        let vault = Arc::new(Vault::open(dir.path(), "pw").unwrap());
        assert_eq!(keys(&CliIdentity::load(&vault).unwrap()), created);
    }

    #[test]
    fn each_group_gets_its_own_capability_and_recovery_keys_that_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let purposes = [
            IdentityPurpose::GroupCapability([1; 32]),
            IdentityPurpose::GroupRecovery([1; 32]),
            IdentityPurpose::GroupCapability([2; 32]),
        ];
        let made: Vec<_> = {
            let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
            let identity = CliIdentity::create(&vault).unwrap();
            purposes
                .iter()
                .map(|purpose| identity.ensure_public_key(purpose.clone()).unwrap())
                .collect()
        };
        let root =
            |identity: &CliIdentity| identity.ensure_public_key(IdentityPurpose::Root).unwrap();
        let vault = Arc::new(Vault::open(dir.path(), "pw").unwrap());
        let identity = CliIdentity::load(&vault).unwrap();
        assert!(!made.contains(&root(&identity)));
        assert!(made[0] != made[1] && made[0] != made[2] && made[1] != made[2]);
        for (purpose, key) in purposes.iter().zip(&made) {
            assert_eq!(identity.ensure_public_key(purpose.clone()).unwrap(), *key);
            let signature = SecureIdentity::sign(&identity, purpose.clone(), b"challenge").unwrap();
            assert!(key.verify(b"challenge", &signature).is_ok());
        }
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

    fn checkpoint(generation: u64) -> SealedCheckpoint {
        let bytes = format!("state {generation}").into_bytes();
        SealedCheckpoint {
            generation,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        }
    }

    #[test]
    fn successive_commits_do_not_unseal_the_previous_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
        let mut store = SealedCheckpointStore::new(vault);
        store.replace(0, checkpoint(1)).unwrap();

        let before = crate::vault::LOADS.with(|count| count.get());
        for generation in 2..=10 {
            store
                .replace(generation - 1, checkpoint(generation))
                .unwrap();
        }

        assert_eq!(crate::vault::LOADS.with(|count| count.get()), before);
        assert_eq!(store.load().unwrap().unwrap(), checkpoint(10));
    }

    #[test]
    fn a_stale_generation_is_refused_without_rereading_and_after_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
        let mut store = SealedCheckpointStore::new(vault);
        store.replace(0, checkpoint(1)).unwrap();
        store.replace(1, checkpoint(2)).unwrap();

        assert_eq!(store.replace(1, checkpoint(2)), Err(StorageError::Conflict));
        assert_eq!(store.replace(1, checkpoint(2)), Err(StorageError::Conflict));
        store.replace(2, checkpoint(3)).unwrap();
        assert_eq!(store.load().unwrap().unwrap(), checkpoint(3));
    }

    #[test]
    fn a_reopened_store_reads_the_generation_from_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        {
            let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
            let mut store = SealedCheckpointStore::new(vault);
            store.replace(0, checkpoint(1)).unwrap();
            store.replace(1, checkpoint(2)).unwrap();
        }
        let vault = Arc::new(Vault::open(dir.path(), "pw").unwrap());
        let mut store = SealedCheckpointStore::new(vault);

        assert_eq!(store.replace(0, checkpoint(1)), Err(StorageError::Conflict));
        store.replace(2, checkpoint(3)).unwrap();
    }
}
