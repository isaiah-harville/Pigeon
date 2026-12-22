// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn owner_only_registration_can_submit_first_epoch_zero_commit() {
    let (directory, mut groups) = temp_store(config());
    let group = groups.register_at(registration(1), 0).unwrap();
    assert!(groups.can_append(&group.capability(0)));
    let mut coordinator = coordinator_store(&directory, 0);
    let receipt = coordinator
        .submit(
            *group.id(),
            group.capability(0).capability_id,
            0,
            b"first".to_vec(),
            1,
        )
        .unwrap();
    assert_eq!(receipt.claimed_base_epoch, 0);
}

#[test]
fn group_one_opaque_entry_waits_for_every_active_reader() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    let receipt = store
        .append(&group.capability(0), b"opaque ciphertext".to_vec(), 1)
        .unwrap();

    store
        .advance(&group.capability(0), receipt.sequence)
        .unwrap();
    assert_eq!(store.entry_count(group.id()), 1);
    store
        .advance(&group.capability(1), receipt.sequence)
        .unwrap();
    assert_eq!(store.entry_count(group.id()), 1);
    store
        .advance(&group.capability(2), receipt.sequence)
        .unwrap();
    assert_eq!(store.entry_count(group.id()), 0);
}

#[test]
fn group_duplicate_append_is_stored_once() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    let first = store
        .append(&group.capability(0), b"same ciphertext".to_vec(), 1)
        .unwrap();
    let replay = store
        .append(&group.capability(0), b"same ciphertext".to_vec(), 2)
        .unwrap();

    assert_eq!(first, replay);
    assert_eq!(store.entry_count(group.id()), 1);
}

#[test]
fn group_capability_and_cursor_checks_fail_closed() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    let receipt = store
        .append(&group.capability(0), b"ciphertext".to_vec(), 1)
        .unwrap();
    store
        .advance(&group.capability(0), receipt.sequence)
        .unwrap();

    store
        .advance(&group.capability(0), receipt.sequence)
        .unwrap();
    assert_eq!(
        store.advance(&group.capability(0), receipt.sequence + 1),
        Err(StoreError::StaleCursor)
    );
    let mut forged = group.capability(0);
    forged.capability_id[0] ^= 1;
    assert_eq!(store.fetch(&forged, 0), Err(StoreError::Unauthorized));
}

#[test]
fn group_slow_reader_remains_bounded_by_explicit_quotas_and_ttl() {
    let mut limits = config();
    limits.max_entries_per_group = 2;
    limits.max_total_bytes = 8;
    let (_directory, mut store) = temp_store(limits);
    let group = store.register_at(registration(2), 0).unwrap();
    store.append(&group.capability(0), vec![1; 4], 1).unwrap();
    store.append(&group.capability(0), vec![2; 4], 2).unwrap();
    assert_eq!(
        store.append(&group.capability(0), vec![3; 4], 3),
        Err(StoreError::AtCapacity)
    );

    store.expire(62);
    assert_eq!(store.entry_count(group.id()), 0);
    assert_eq!(store.total_bytes(), 0);
}

#[test]
fn atomic_replacement_rotates_all_ids_and_revokes_removed_members() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    store
        .append(&group.capability(0), b"ciphertext".to_vec(), 1)
        .unwrap();
    let replacements = vec![
        CapabilityRegistration {
            capability_id: [111; 32],
            public_key: test_key(1),
            can_append: true,
            can_read: true,
            can_control: true,
        },
        CapabilityRegistration {
            capability_id: [112; 32],
            public_key: test_key(2),
            can_append: true,
            can_read: true,
            can_control: false,
        },
        CapabilityRegistration {
            capability_id: [114; 32],
            public_key: test_key(4),
            can_append: true,
            can_read: true,
            can_control: false,
        },
    ];
    store
        .replace_capabilities(&group.capability(0), 0, 1, test_key(1), replacements, 0)
        .unwrap();

    for old in [
        group.capability(0),
        group.capability(1),
        group.capability(2),
    ] {
        assert_eq!(store.fetch(&old, 0), Err(StoreError::Unauthorized));
    }
    let retained = store.resolve_capability(*group.id(), [112; 32], 0).unwrap();
    assert_eq!(store.fetch(&retained, 0).unwrap().len(), 1);
    let joined = store.resolve_capability(*group.id(), [114; 32], 0).unwrap();
    assert!(store.fetch(&joined, 0).unwrap().is_empty());
}

#[test]
fn replacement_rejects_replay_and_cannot_demote_permanent_owner() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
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
        .replace_capabilities(
            &group.capability(0),
            0,
            1,
            test_key(1),
            replacements.clone(),
            0,
        )
        .unwrap();
    let owner = store.resolve_capability(*group.id(), [111; 32], 0).unwrap();
    assert_eq!(
        store.replace_capabilities(&owner, 0, 1, test_key(1), replacements.clone(), 0),
        Err(StoreError::StaleGeneration)
    );
    let mut demoted = replacements;
    demoted[0].can_control = false;
    assert_eq!(
        store.replace_capabilities(&owner, 1, 2, test_key(1), demoted, 0),
        Err(StoreError::InvalidRegistration)
    );
}

#[test]
fn an_owner_alone_can_admit_a_first_member() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(1), 0).unwrap();
    let replacements = (0..2)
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

    let joined = store.resolve_capability(*group.id(), [112; 32], 0).unwrap();
    assert!(store.fetch(&joined, 0).unwrap().is_empty());
}

#[test]
fn permanent_owner_tombstones_group_until_offline_readers_can_fetch_dissolution() {
    let (_directory, mut store) = temp_store(config());
    let group = store.register_at(registration(3), 0).unwrap();
    store
        .append(&group.capability(0), b"ciphertext".to_vec(), 1)
        .unwrap();

    store.revoke_group(&group.capability(0), 0, 10).unwrap();

    assert_eq!(store.entry_count(group.id()), 1);
    assert_eq!(store.fetch(&group.capability(1), 0).unwrap().len(), 1);
    assert_eq!(
        store.append(&group.capability(0), b"later".to_vec(), 11),
        Err(StoreError::Unauthorized)
    );
    assert_eq!(
        store.replace_capabilities(&group.capability(0), 0, 1, test_key(1), vec![], 0),
        Err(StoreError::Unauthorized)
    );

    store.expire_at(71);
    assert_eq!(
        store.fetch(&group.capability(1), 0),
        Err(StoreError::Unauthorized)
    );
    assert_eq!(store.total_bytes(), 0);
    assert_eq!(
        store.register_at(registration(3), 0),
        Err(StoreError::AlreadyRegistered)
    );
}

#[test]
fn a_waiting_push_is_still_due_only_while_the_reader_has_something_to_fetch() {
    let (directory, mut store) = temp_store(config());
    let group = store.register_at(registration(2), 0).unwrap();
    let reader = group.capability(1);
    let unread = |store: &Store| store.unread(group.id(), &reader.capability_id, 5);
    assert_eq!(unread(&store), Some(false));
    let receipt = store
        .append(&group.capability(0), b"entry".to_vec(), 5)
        .unwrap();
    assert_eq!(unread(&store), Some(true));
    store.advance(&reader, receipt.sequence).unwrap();
    assert_eq!(unread(&store), Some(false));
    store.revoke_group(&group.capability(0), 0, 5).unwrap();
    assert_eq!(unread(&store), Some(true));
    assert_eq!(store.unread(group.id(), &[0; 32], 5), None);

    let mut coordinator = coordinator_store(&directory, 0);
    let submitter = group.capability(0).capability_id;
    coordinator
        .submit(*group.id(), submitter, 0, b"commit".to_vec(), 5)
        .unwrap();
    assert!(coordinator.has_candidate_since(group.id(), 5));
    assert!(!coordinator.has_candidate_since(group.id(), 6));
}

#[test]
fn one_group_cannot_store_past_its_own_byte_limit() {
    let mut limits = config();
    limits.max_group_bytes = 10;
    let (_directory, mut store) = temp_store(limits);
    let full = store.register_at(registration(2), 0).unwrap();
    let mut second = registration(2);
    second.coordination_id = [8; 32];
    let other = store.register_at(second, 0).unwrap();
    let first = store.append(&full.capability(0), vec![1; 6], 1).unwrap();
    assert_eq!(
        store.append(&full.capability(0), vec![2; 6], 1),
        Err(StoreError::AtCapacity)
    );
    assert!(store.append(&other.capability(0), vec![2; 6], 1).is_ok());
    for reader in 0..2 {
        store
            .advance(&full.capability(reader), first.sequence)
            .unwrap();
    }
    assert!(store.append(&full.capability(0), vec![2; 6], 1).is_ok());
}
