// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn inactive_group_reactivates_without_resetting_authorization_or_sequence() {
    let directory = tempdir().unwrap();
    let mut limits = config();
    limits.max_groups = 1;
    limits.lease_secs = 5;
    limits.ttl_secs = 60;
    let mut store = open_store(&directory, limits.clone(), 1);
    let first = registration(3);
    let group = store.register_at(first.clone(), 1).unwrap();
    store.append(&group.capability(0), vec![1], 2).unwrap();
    store.expire_at(8);
    assert!(!store.groups_active_for_test(&first.coordination_id));
    assert_eq!(store.total_bytes(), 1);
    assert!(store.contains_group(&first.coordination_id));
    assert!(store.register_at(first.clone(), 8).is_ok());
    let mut stale = first.clone();
    stale.capabilities[1].capability_id = [44; 32];
    assert_eq!(
        store.register_at(stale, 8),
        Err(StoreError::AlreadyRegistered)
    );
    let mut second = registration(3);
    second.coordination_id = [8; 32];
    store.register_at(second, 8).unwrap();
    assert_eq!(
        store.activate(&group.capability(1), 8),
        Err(StoreError::AtCapacity)
    );
    drop(store);
    let mut store = open_store(&directory, limits, 14);
    let reader = store
        .resolve_capability(first.coordination_id, group.capability(1).capability_id, 0)
        .unwrap();
    store.activate(&reader, 14).unwrap();
    assert_eq!(store.fetch(&reader, 0).unwrap()[0].ciphertext, vec![1]);
    assert_eq!(
        store
            .append(&group.capability(0), vec![2], 15)
            .unwrap()
            .sequence,
        2
    );
}

#[test]
fn removed_capability_cannot_reactivate_inactive_group() {
    let directory = tempdir().unwrap();
    let mut limits = config();
    limits.lease_secs = 5;
    let mut store = open_store(&directory, limits, 1);
    let group = store.register_at(registration(3), 1).unwrap();
    let removed = group.capability(2);
    let retained = group.capability(1);
    let mut replacements = registration(3).capabilities;
    replacements[2].capability_id = [104; 32];
    replacements[2].public_key = test_key(4);
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), replacements, 0)
        .unwrap();
    store.expire_at(7);
    assert!(
        store
            .resolve_capability(*group.id(), removed.capability_id, 0)
            .is_none()
    );
    assert_eq!(store.activate(&removed, 7), Err(StoreError::Unauthorized));
    store.activate(&retained, 7).unwrap();
    assert_eq!(
        store
            .append(&group.capability(0), vec![7], 8)
            .unwrap()
            .sequence,
        1
    );
}

#[test]
fn inactive_ciphertext_still_counts_toward_byte_quota_after_restart() {
    let directory = tempdir().unwrap();
    let mut limits = config();
    limits.lease_secs = 5;
    limits.ttl_secs = 60;
    limits.max_total_bytes = 1;
    let mut store = open_store(&directory, limits.clone(), 1);
    let first = store.register_at(registration(3), 1).unwrap();
    store.append(&first.capability(0), vec![1], 2).unwrap();
    store.expire_at(8);
    drop(store);
    let mut store = open_store(&directory, limits, 8);
    assert_eq!(store.total_bytes(), 1);
    let mut second = registration(3);
    second.coordination_id = [8; 32];
    let second = store.register_at(second, 8).unwrap();
    assert_eq!(
        store.append(&second.capability(0), vec![2], 8),
        Err(StoreError::AtCapacity)
    );
}

#[test]
fn unused_registration_is_reclaimed_before_durable_capacity_check() {
    let directory = tempdir().unwrap();
    let mut limits = config();
    limits.max_groups = 1;
    let mut store = open_store(&directory, limits.clone(), 1);
    store.register_at(registration(3), 0).unwrap();
    drop(store);

    let mut restored = open_store(&directory, limits, 62);
    let mut replacement = registration(3);
    replacement.coordination_id = [11; 32];
    assert!(restored.register_at(replacement, 0).is_ok());
}

#[test]
fn durable_expired_id_rejects_a_new_controller_after_restart() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 1);
    let original = registration(3);
    store.register_at(original.clone(), 0).unwrap();
    drop(store);
    let mut restored = open_store(&directory, config(), 62);
    let mut takeover = original;
    takeover.permanent_controller_public_key = test_key(2);
    takeover.capabilities[1].can_control = true;
    assert_eq!(
        restored.register_at(takeover, 0),
        Err(StoreError::AlreadyRegistered)
    );
    let mut changed = registration(3);
    changed.authorization_generation = 1;
    assert_eq!(
        restored.register_at(changed, 0),
        Err(StoreError::AlreadyRegistered)
    );
}

#[test]
fn coordinator_activity_keeps_group_authorization_across_restart() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 1);
    let group = store.register_at(registration(3), 0).unwrap();
    store.mark_coordinator_activity(group.id());
    drop(store);

    let restored = open_store(&directory, config(), 62);
    assert!(
        restored
            .resolve_capability(*group.id(), group.capability(0).capability_id, 0)
            .is_some()
    );
}

#[test]
fn operator_can_reclaim_empty_registration_across_restart() {
    let directory = tempdir().unwrap();
    CoordinatorJournal::open(directory.path(), &test_key(77)).unwrap();
    let mut limits = config();
    limits.max_groups = 1;
    let mut store = open_store(&directory, limits.clone(), 1);
    let idle = store.register_at(registration(3), 0).unwrap();
    drop(store);

    assert!(reclaim_empty_group(directory.path(), idle.id()).unwrap());
    let mut restored = open_store(&directory, limits, 2);
    let mut takeover = registration(3);
    takeover.permanent_controller_public_key = test_key(2);
    takeover.capabilities[1].can_control = true;
    assert_eq!(
        restored.register_at(takeover, 0),
        Err(StoreError::AlreadyRegistered)
    );
    let mut replacement = registration(3);
    replacement.coordination_id = [11; 32];
    assert!(restored.register_at(replacement, 0).is_ok());
}

#[test]
fn operator_reclamation_refuses_unread_ciphertext() {
    let directory = tempdir().unwrap();
    CoordinatorJournal::open(directory.path(), &test_key(77)).unwrap();
    let mut store = open_store(&directory, config(), 1);
    let group = store.register_at(registration(3), 0).unwrap();
    store
        .append(&group.capability(0), b"unread".to_vec(), 2)
        .unwrap();
    drop(store);

    assert!(!reclaim_empty_group(directory.path(), group.id()).unwrap());
    let restored = open_store(&directory, config(), 3);
    assert_eq!(restored.fetch(&group.capability(1), 0).unwrap().len(), 1);
}

#[test]
fn operator_reclamation_preserves_coordinator_receipt_head() {
    let directory = tempdir().unwrap();
    let mut coordinator = coordinator_store(&directory, 1);
    let mut group_store = open_store(&directory, config(), 1);
    let group = group_store.register_at(registration(3), 0).unwrap();
    let first = coordinator
        .submit(*group.id(), [1; 32], 1, b"candidate".to_vec(), 1)
        .unwrap();
    coordinator.expire_at(62);
    drop(coordinator);
    drop(group_store);

    assert!(reclaim_empty_group(directory.path(), group.id()).unwrap());
    let mut coordinator = coordinator_store(&directory, 62);
    let next = coordinator
        .submit(*group.id(), [1; 32], 2, b"next".to_vec(), 62)
        .unwrap();
    assert_eq!(next.sequence, first.sequence + 1);
    assert_eq!(next.prior_receipt_hash, first.receipt_hash());
}

#[test]
fn durable_group_state_survives_restart_with_rotation_cursors_and_tombstone() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 1);
    let group = store.register_at(registration(3), 0).unwrap();
    let receipt = store
        .append(&group.capability(0), b"durable ciphertext".to_vec(), 2)
        .unwrap();
    store
        .advance(&group.capability(1), receipt.sequence)
        .unwrap();
    let replacements = (0..3)
        .map(|index| CapabilityRegistration {
            capability_id: [(index + 111) as u8; 32],
            public_key: test_key((index + 1) as u8),
            can_append: true,
            can_read: true,
            can_control: index == 0,
        })
        .collect::<Vec<_>>();
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), replacements, 0)
        .unwrap();
    let owner = store.resolve_capability(*group.id(), [111; 32], 0).unwrap();
    store.revoke_group(&owner, 1, 3).unwrap();
    drop(store);

    let mut restored = open_store(&directory, config(), 4);
    let reader = restored
        .resolve_capability(*group.id(), [112; 32], 0)
        .unwrap();
    assert!(restored.fetch(&reader, 0).unwrap().is_empty());
    let unread = restored
        .resolve_capability(*group.id(), [113; 32], 0)
        .unwrap();
    assert_eq!(restored.fetch(&unread, 0).unwrap().len(), 1);
    assert_eq!(
        restored.append(&owner, b"rejected".to_vec(), 4),
        Err(StoreError::Unauthorized)
    );

    restored.expire_at(64);
    drop(restored);
    let mut expired = open_store(&directory, config(), 64);
    assert!(
        expired
            .resolve_capability(*group.id(), [112; 32], 0)
            .is_none()
    );
    assert_eq!(
        expired.register_at(registration(3), 0),
        Err(StoreError::AlreadyRegistered)
    );
}

#[test]
fn durable_group_state_rejects_corrupt_ciphertext_on_restart() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 1);
    let group = store.register_at(registration(3), 0).unwrap();
    store
        .append(&group.capability(0), b"durable ciphertext".to_vec(), 2)
        .unwrap();
    drop(store);

    let connection = rusqlite::Connection::open(directory.path().join(GROUP_DATABASE)).unwrap();
    connection
        .execute("UPDATE entries SET ciphertext = X''", [])
        .unwrap();
    drop(connection);

    assert!(matches!(
        Store::durable(config(), GroupJournal::open(directory.path()).unwrap(), 3),
        Err(DurableError::Corrupt("invalid group entry"))
    ));
}

#[test]
fn a_restart_with_lower_limits_keeps_every_group_and_refuses_only_new_entries() {
    let directory = tempdir().unwrap();
    let mut store = open_store(&directory, config(), 1);
    let mut second = registration(3);
    second.coordination_id = [8; 32];
    let groups = [registration(3), second].map(|group| store.register_at(group, 1).unwrap());
    for (group, entry) in groups.iter().zip([b"first", b"other"]) {
        for copy in 0..3 {
            let mut entry = entry.to_vec();
            entry.push(copy);
            store.append(&group.capability(0), entry, 1).unwrap();
        }
    }
    drop(store);

    let mut lower = config();
    lower.max_groups = 1;
    lower.max_capabilities_per_group = 2;
    lower.max_entries_per_group = 1;
    lower.max_entry_bytes = 5;
    lower.max_group_bytes = 5;
    lower.max_total_bytes = 5;
    lower.lease_secs = 5;
    let mut restored = open_store(&directory, lower.clone(), 2);
    for group in &groups {
        assert_eq!(restored.fetch(&group.capability(1), 0).unwrap().len(), 3);
        assert!(
            restored
                .append(&group.capability(0), b"new".to_vec(), 2)
                .is_err()
        );
    }
    restored.expire_at(20);
    restored.activate(&groups[0].capability(1), 20).unwrap();
    assert_eq!(
        restored.fetch(&groups[0].capability(1), 0).unwrap().len(),
        3
    );
}
