// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::vault::{TEST_COST, Vault};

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
