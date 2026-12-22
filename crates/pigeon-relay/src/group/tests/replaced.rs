// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A replaced capability reads the coordinator log within its bounds only.

use super::*;
use crate::group::store::REPLACED_GENERATIONS;

/// Every capability of `registration(3)` under ids that name `generation`.
fn rotated(generation: u64) -> Vec<CapabilityRegistration> {
    let mut capabilities = registration(3).capabilities;
    for (index, capability) in capabilities.iter_mut().enumerate() {
        capability.capability_id = [generation as u8 * 4 + index as u8 + 1; 32];
    }
    capabilities
}

fn owner_at(store: &Store, generation: u64, now: u64) -> GroupCapability {
    store
        .resolve_capability([9; 32], rotated(generation)[0].capability_id, now)
        .unwrap()
}

#[test]
fn a_replaced_capability_reads_the_coordinator_log_until_its_ttl_ends() {
    let mut limits = config();
    limits.replaced_capability_ttl_secs = 10;
    let (_directory, mut store) = temp_store(limits);
    let group = store.register_at(registration(3), 0).unwrap();
    let away = group.capability(2);
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), rotated(1), 5)
        .unwrap();

    assert_eq!(
        store.resolve_capability(*group.id(), away.capability_id, 14),
        Some(away.clone())
    );
    assert!(store.is_replaced(&away, 14));
    assert!(store.can_read_coordinator(&away, 14));
    assert!(!store.can_read(&away));
    assert!(!store.can_append(&away));
    assert_eq!(store.fetch(&away, 0), Err(StoreError::Unauthorized));
    assert_eq!(store.advance(&away, 1), Err(StoreError::Unauthorized));
    store.activate(&away, 14).unwrap();

    assert!(!store.can_read_coordinator(&away, 15));
    assert_eq!(
        store.resolve_capability(*group.id(), away.capability_id, 15),
        None
    );
    assert_eq!(store.activate(&away, 15), Err(StoreError::Unauthorized));
}

#[test]
fn a_replaced_capability_cannot_append_or_control() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    let old_owner = group.capability(0);
    store
        .replace_capabilities(&old_owner, 0, 1, test_key(1), rotated(1), 1)
        .unwrap();

    assert!(store.is_replaced(&old_owner, 1));
    assert_eq!(
        store.append(&old_owner, b"late".to_vec(), 1),
        Err(StoreError::Unauthorized)
    );
    assert_eq!(
        store.replace_capabilities(&old_owner, 1, 2, test_key(1), rotated(2), 1),
        Err(StoreError::Unauthorized)
    );
    assert_eq!(
        store.revoke_group(&old_owner, 1, 1),
        Err(StoreError::Unauthorized)
    );
}

#[test]
fn a_replaced_capability_outlives_a_bounded_number_of_replacements() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    let away = group.capability(2);
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), rotated(1), 1)
        .unwrap();
    for generation in 2..=REPLACED_GENERATIONS {
        let owner = owner_at(&store, generation - 1, 1);
        store
            .replace_capabilities(
                &owner,
                generation - 1,
                generation,
                test_key(1),
                rotated(generation),
                1,
            )
            .unwrap();
        assert!(
            store.can_read_coordinator(&away, 1),
            "generation {generation}"
        );
    }
    let last = REPLACED_GENERATIONS + 1;
    let owner = owner_at(&store, last - 1, 1);
    store
        .replace_capabilities(&owner, last - 1, last, test_key(1), rotated(last), 1)
        .unwrap();
    assert!(!store.can_read_coordinator(&away, 1));
}

#[test]
fn a_large_group_keeps_at_most_one_capability_set_of_replaced_capabilities() {
    let mut limits = config();
    limits.max_capabilities_per_group = 3;
    let (_directory, mut store) = temp_store(limits);
    let group = store.register_at(registration(3), 0).unwrap();
    let first = group.capability(2);
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), rotated(1), 1)
        .unwrap();
    let second = store
        .resolve_capability(*group.id(), rotated(1)[2].capability_id, 1)
        .unwrap();
    store
        .replace_capabilities(&owner_at(&store, 1, 1), 1, 2, test_key(1), rotated(2), 1)
        .unwrap();

    assert!(!store.can_read_coordinator(&first, 1));
    assert!(store.can_read_coordinator(&second, 1));
}

#[test]
fn an_id_a_replacement_brings_back_is_current_again_and_the_store_reopens() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 0);
    let group = store.register_at(registration(3), 0).unwrap();
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), rotated(1), 1)
        .unwrap();
    let returned = group.capability(2);
    let mut reused = rotated(2);
    reused[2].capability_id = returned.capability_id;
    store
        .replace_capabilities(&owner_at(&store, 1, 1), 1, 2, test_key(1), reused, 1)
        .unwrap();
    assert!(store.can_read(&returned));
    assert!(!store.is_replaced(&returned, 1));
    drop(store);

    let reopened = open_store(&directory, config(), 2);
    assert!(reopened.can_read(&returned));
}

#[test]
fn replaced_capabilities_survive_a_restart() {
    let directory = tempdir().unwrap();
    let mut limits = config();
    limits.replaced_capability_ttl_secs = 10;
    let mut store = open_store(&directory, limits.clone(), 0);
    let group = store.register_at(registration(3), 0).unwrap();
    let away = group.capability(2);
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), rotated(1), 2)
        .unwrap();
    drop(store);

    let restored = open_store(&directory, limits.clone(), 3);
    assert!(restored.is_replaced(&away, 3));
    assert!(!restored.can_read(&away));
    drop(restored);

    let expired = open_store(&directory, limits, 13);
    assert!(
        expired.can_append(&owner_at(&expired, 1, 13)),
        "the group itself is still active"
    );
    assert!(!expired.is_replaced(&away, 13));
}
