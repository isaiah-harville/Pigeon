// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Backups of several devices, and copies that someone tampered with.

use super::recovery::*;
use super::*;

#[test]
fn restoring_with_the_old_key_first_keeps_what_only_a_lost_device_had() {
    let (mut phone, old) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &old).unwrap();
    tablet.gets(ALICE, member(ALICE), "2", "only on the tablet");
    tablet.sync();
    drop(tablet);
    restore(&mut phone, &old).unwrap();
    let new = turn_on(&mut phone);
    phone.sync();
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["before", "only on the tablet"]);
}

/// The device can stop right after the restore, before any sync.
#[test]
fn a_restored_key_is_never_the_newest() {
    for shares_keys in BOTH {
        let (phone, key) = backed_up(shares_keys);
        let mut next = new_device(&phone.store, shares_keys, 2);
        next.now = phone.now;
        let now = next.now;
        next.syncer().restore_backup(&key, now).unwrap();
        let mut old = phone;
        let restored: Vec<_> = old.syncer().ring().unwrap();
        let ring = next.syncer().ring().unwrap();
        let writes_with = key::writer(&ring).unwrap().id();
        assert!(restored.iter().all(|key| key.id() != writes_with));
        assert_eq!(ring.len(), restored.len() + 1);
    }
}

#[test]
fn a_copy_from_the_future_shows_no_later_date_than_now() {
    let (mut phone, key) = backed_up(false);
    phone.now += 100 * DAY;
    phone.sync();
    let mut next = new_device(&phone.store, false, 2);
    let found = next.syncer().find_backup(&key, START).unwrap();
    assert_eq!(found.backed_up_at_ms, Some(START));
}

#[test]
fn a_device_that_stops_sharing_keys_does_not_wait_for_them() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "under a shared key");
    phone.sync();
    let mut tablet = Device::open(MemoryKeys::default(), phone.store.clone(), 2);
    assert!(tablet.sync().waiting_for_keys);
    tablet.shares_keys = false;
    tablet.gets(ALICE, member(ALICE), "2", "on the tablet");
    let key = turn_on(&mut tablet);
    assert!(!tablet.sync().waiting_for_keys);
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(ALICE), ["on the tablet"]);
}

#[test]
fn a_deletion_that_never_left_the_device_spares_a_lost_devices_messages() {
    let (mut phone, old) = backed_up(false);
    let mut lost = new_device(&phone.store, false, 2);
    restore(&mut lost, &old).unwrap();
    let mut laptop = new_device(&phone.store, false, 3);
    restore(&mut laptop, &old).unwrap();
    restore(&mut phone, &old).unwrap();
    lost.gets(ALICE, member(ALICE), "2", "last words");
    lost.sync();
    let new = turn_on(&mut laptop);
    laptop.sync();
    phone.now = laptop.now;
    phone.history.delete_all(phone.now).unwrap();
    restore(&mut phone, &new).unwrap();
    let mut next = new_device(&phone.store, false, 4);
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["last words"]);
}
