// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keys that change, come late, or are missing.

use super::*;

#[test]
fn a_device_without_the_key_waits_and_makes_no_new_one() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    let mut tablet = Device::open(phone.keys.on_another_device(), phone.store.clone(), 2);
    tablet.gets(BOB, member(BOB), "2", "kept here meanwhile");
    let done = tablet.sync();
    assert!(done.waiting_for_keys);
    assert!(tablet.keys.all().unwrap().is_empty());
    assert_eq!(phone.store.entries().len(), 1);
    assert_eq!(tablet.lines(BOB), ["kept here meanwhile"]);

    tablet.keys.arrive();
    let done = tablet.sync();
    assert!(!done.waiting_for_keys);
    assert_eq!(tablet.lines(ALICE), ["old"]);
    assert_eq!(phone.store.entries().len(), 2);
}

#[test]
fn a_store_with_nothing_to_hold_makes_no_key() {
    let mut phone = Device::first();
    phone.sync();
    assert!(phone.keys.all().unwrap().is_empty());
}

#[test]
fn devices_that_each_made_a_key_end_up_with_both() {
    let mut phone = Device::first();
    let mut tablet = Device::open(phone.keys.on_another_device(), MemoryStore::default(), 2);
    phone.gets(ALICE, member(ALICE), "1", "phone");
    tablet.gets(ALICE, member(ALICE), "2", "tablet");
    phone.sync();
    tablet.sync();
    let both = phone.store.clone();
    both.put(&tablet.store.entries()).unwrap();
    tablet.store = both;
    let mut devices = [phone, tablet];
    settle(&mut devices);
    for device in &devices {
        assert_eq!(device.lines(ALICE), ["phone", "tablet"]);
        assert_eq!(device.keys.all().unwrap().len(), 2);
    }
}

#[test]
fn a_new_key_seals_new_entries_and_the_old_key_opens_only_old_ones() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    let removed = Device::beside(&phone, 2);
    let old_key = removed.keys.all().unwrap()[0].id();
    let new_key = phone.rotate().unwrap();
    phone.gets(ALICE, member(ALICE), "2", "new");
    phone.sync();
    let by_key: Vec<_> = phone.store.entries().iter().map(|e| e.key_id).collect();
    assert_eq!(by_key, [old_key, new_key]);

    let mut removed = removed;
    let done = removed.sync();
    assert_eq!(removed.lines(ALICE), ["old"]);
    assert!(done.waiting_for_keys);
}

#[test]
fn a_deletion_removes_entries_written_under_every_key() {
    let mut phone = Device::first();
    let message = phone.gets(ALICE, member(ALICE), "1", "secret");
    let mut tablet = Device::beside(&phone, 2);
    phone.sync();
    phone.rotate().unwrap();
    tablet.keys.arrive();
    tablet.now -= MINUTE;
    tablet.gets(ALICE, member(ALICE), "1", "secret");
    tablet.sync();
    assert_eq!(phone.store.entries().len(), 2, "one name under each key");
    phone.history.delete_for_me(&message).unwrap();
    phone.sync();
    assert_eq!(phone.store.entries().len(), 1, "only the marker");
}

#[test]
fn keys_that_cannot_be_read_stop_the_sync_and_nothing_else() {
    struct Locked;
    impl HistoryKeys for Locked {
        fn all(&self) -> Result<Vec<HistoryKey>, HistoryStoreError> {
            Err(HistoryStoreError::KeysUnavailable)
        }
        fn add(&self, _: &HistoryKey) -> Result<(), HistoryStoreError> {
            unreachable!()
        }
        fn remove(&self, _: HistoryKeyId) -> Result<(), HistoryStoreError> {
            unreachable!()
        }
        fn recovery(&self) -> Result<Vec<RecoverySetup>, HistoryStoreError> {
            unreachable!()
        }
        fn add_recovery(&self, _: &RecoverySetup) -> Result<(), HistoryStoreError> {
            unreachable!()
        }
        fn remove_recovery(&self, _: [u8; 16]) -> Result<(), HistoryStoreError> {
            unreachable!()
        }
    }
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "while locked");
    let stopped = Syncer {
        keys: KeyRing::Shared(&Locked),
        ..phone.syncer()
    }
    .sync(START);
    assert!(matches!(
        stopped,
        Err(HistoryError::Store(HistoryStoreError::KeysUnavailable))
    ));
    phone.gets(ALICE, member(ALICE), "2", "still locked");
    assert_eq!(phone.lines(ALICE), ["while locked", "still locked"]);
    phone.sync();
    assert_eq!(phone.store.entries().len(), 2);
}

#[test]
fn a_reset_key_store_gets_a_new_key_and_every_entry_again() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    let lost = phone.keys.all().unwrap()[0].id();
    phone.keys.remove(lost).unwrap();
    assert!(!phone.sync().waiting_for_keys);
    assert_ne!(phone.keys.all().unwrap()[0].id(), lost);
    let sent = phone.store.entries().len();
    phone.sync();
    assert_eq!(phone.store.entries().len(), sent, "once");

    let mut new_phone = Device::beside(&phone, 2);
    new_phone.sync();
    assert_eq!(new_phone.lines(ALICE), ["old"]);
}

#[test]
fn a_key_that_was_only_gone_for_a_while_opens_what_came_meanwhile() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let away = phone.keys.on_another_device();
    let here = std::mem::replace(&mut phone.keys, away);
    tablet.gets(ALICE, member(ALICE), "2", "meanwhile");
    tablet.sync();
    phone.sync();
    assert_eq!(phone.lines(ALICE), ["old"]);
    phone.keys = here;
    phone.sync();
    assert_eq!(phone.lines(ALICE), ["old", "meanwhile"]);
}
