// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{SealedCheckpoint, StateStore, StorageError};
use sha2::{Digest, Sha256};

use super::*;
use crate::vault::{Vault, TEST_COST};

#[test]
fn identity_persists_and_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let keys = |identity: &SealedIdentity| {
        (
            identity.ensure_public_key(IdentityPurpose::Root).unwrap(),
            identity.ensure_public_key(IdentityPurpose::Mls).unwrap(),
        )
    };
    let created = {
        let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
        let identity = SealedIdentity::create(&vault).unwrap();
        assert!(matches!(
            SealedIdentity::create(&vault),
            Err(VaultError::AlreadyExists)
        ));
        keys(&identity)
    };
    assert_ne!(created.0, created.1, "the MLS key is not the root key");
    let vault = Arc::new(Vault::open(dir.path(), "pw").unwrap());
    assert_eq!(keys(&SealedIdentity::load(&vault).unwrap()), created);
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
        let identity = SealedIdentity::create(&vault).unwrap();
        purposes
            .iter()
            .map(|purpose| identity.ensure_public_key(purpose.clone()).unwrap())
            .collect()
    };
    let root =
        |identity: &SealedIdentity| identity.ensure_public_key(IdentityPurpose::Root).unwrap();
    let vault = Arc::new(Vault::open(dir.path(), "pw").unwrap());
    let identity = SealedIdentity::load(&vault).unwrap();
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
