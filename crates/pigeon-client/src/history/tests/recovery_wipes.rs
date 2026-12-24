// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Deleting all history, beside backups that other devices rely on.

use super::recovery::*;
use super::*;

fn delete_all(device: &mut Device) {
    device.now += 1_000;
    let now = device.now;
    device.history.delete_all(now).unwrap();
}

#[test]
fn a_backup_under_another_key_fills_again_after_one_device_empties_the_store() {
    let (mut phone, _) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    tablet.gets(ALICE, member(ALICE), "2", "on the tablet");
    let key = turn_on(&mut tablet);
    tablet.sync();
    delete_all(&mut phone);
    phone.sync();
    tablet.sync();
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(ALICE), ["on the tablet"]);
}

#[test]
fn a_device_lost_while_it_empties_the_store_takes_no_backup_with_it() {
    for calls in 0..12 {
        let (mut phone, key) = backed_up(false);
        let mut tablet = new_device(&phone.store, false, 2);
        restore(&mut tablet, &key).unwrap();
        tablet.gets(ALICE, member(ALICE), "2", "later");
        tablet.sync();
        delete_all(&mut phone);
        *phone.store.fail_after.lock().unwrap() = Some(calls);
        let _ = phone.try_sync();
        *phone.store.fail_after.lock().unwrap() = None;
        tablet.sync();
        let mut next = new_device(&phone.store, false, 3);
        restore(&mut next, &key).unwrap();
        let back = next.lines(ALICE);
        assert!(
            back.contains(&"later".into()) || tablet.lines(ALICE).is_empty(),
            "{calls}: {back:?}"
        );
    }
}

#[test]
fn a_device_that_once_deleted_everything_can_restore_a_backup() {
    for hears_of_new_key in [false, true] {
        let (mut phone, mut key) = backed_up(false);
        let mut tablet = new_device(&phone.store, false, 2);
        if hears_of_new_key {
            restore(&mut tablet, &key).unwrap();
            key = turn_on(&mut phone);
            phone.sync();
            tablet.sync();
        } else {
            tablet.gets(ALICE, member(ALICE), "2", "long gone");
        }
        phone.gets(ALICE, member(ALICE), "3", "on the phone");
        phone.sync();
        tablet.now = phone.now;
        delete_all(&mut tablet);
        restore(&mut tablet, &key).unwrap();
        assert!(tablet.lines(ALICE).contains(&"on the phone".into()));
        phone.sync();
        assert_eq!(phone.lines(ALICE), ["before", "on the phone"]);
    }
}

#[test]
fn a_store_that_lost_everything_shows_no_date_until_all_is_back() {
    let (mut phone, key) = backed_up(false);
    phone.store.replace(Vec::new());
    phone.store.replace_copies(Vec::new());
    for calls in 0..20 {
        *phone.store.fail_after.lock().unwrap() = Some(calls);
        let is_done = phone.try_sync().is_ok();
        *phone.store.fail_after.lock().unwrap() = None;
        let status = phone.history.recovery_status().unwrap();
        let mut next = new_device(&phone.store, false, 3);
        let now = phone.now;
        let found = next.syncer().find_backup(&key, now);
        let dated = found.is_ok_and(|found| found.backed_up_at_ms.is_some());
        let is_back = !phone.store.entries().is_empty();
        assert!(is_back || !dated, "a date before the entries");
        if is_done {
            assert!(!status.needs_sync);
            return;
        }
        assert!(is_back || status.needs_sync || calls < 2);
    }
    panic!("the sync never ends");
}

#[test]
fn a_device_that_hears_of_a_deletion_goes_on_with_a_key_nobody_retired() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &key).unwrap();
    delete_all(&mut tablet);
    tablet.sync();
    phone.now = tablet.now;
    phone.sync();
    phone.gets(ALICE, member(ALICE), "2", "since");
    phone.sync();
    restore(&mut tablet, &key).unwrap();
    assert_eq!(tablet.lines(ALICE), ["since"]);
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(ALICE), ["since"]);
}

#[test]
fn a_replacement_before_hearing_of_a_deletion_brings_nothing_back() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &key).unwrap();
    delete_all(&mut phone);
    phone.sync();
    tablet.now = phone.now;
    let new = turn_on(&mut tablet);
    tablet.sync();
    assert!(tablet.lines(ALICE).is_empty());
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &new).unwrap();
    assert!(next.lines(ALICE).is_empty());
}

#[test]
fn turning_off_before_hearing_of_a_deletion_still_deletes() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &key).unwrap();
    delete_all(&mut phone);
    phone.sync();
    tablet.now = phone.now;
    turn_off(&mut tablet);
    tablet.sync();
    assert!(tablet.lines(ALICE).is_empty());
}

#[test]
fn a_second_deletion_by_a_slower_clock_reaches_the_other_device() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &key).unwrap();
    tablet.now += 10 * MINUTE;
    delete_all(&mut tablet);
    tablet.sync();
    phone.sync();
    tablet.gets(ALICE, member(ALICE), "2", "since");
    tablet.sync();
    let mark = |device: &Device| device.history.state().unwrap().recovery.wipe;
    let first = mark(&phone);
    delete_all(&mut phone);
    let second = mark(&phone);
    assert!(second != first);
    phone.sync();
    tablet.sync();
    assert!(mark(&tablet) == second);
}

/// The phone backs up under one key. The tablet has its own on the same store,
/// and once deleted everything.
fn beside_another_backup() -> (Device, RecoveryKey, Device) {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    tablet.now = phone.now;
    turn_on(&mut tablet);
    tablet.sync();
    delete_all(&mut tablet);
    tablet.sync();
    phone.sync();
    (phone, key, tablet)
}

fn comes_back(store: &MemoryStore, key: &RecoveryKey) -> Vec<String> {
    let mut next = new_device(store, false, 3);
    restore(&mut next, key).unwrap();
    next.lines(ALICE)
}

#[test]
fn a_device_with_its_own_backup_does_not_restore_another_over_it() {
    let (phone, key, mut tablet) = beside_another_backup();
    let refused = refusal(restore(&mut tablet, &key));
    assert_eq!(refused, RecoveryError::OtherKeyInUse);
    assert_eq!(comes_back(&phone.store, &key), ["before"]);
}

#[test]
fn another_backup_is_restored_once_the_own_one_is_off() {
    for syncs_between in [true, false] {
        let (phone, key, mut tablet) = beside_another_backup();
        turn_off(&mut tablet);
        if syncs_between {
            tablet.sync();
        }
        restore(&mut tablet, &key).unwrap();
        assert_eq!(tablet.lines(ALICE), ["before"]);
        assert_eq!(comes_back(&phone.store, &key), ["before"]);
    }
}

#[test]
fn a_first_key_leaves_the_mark_of_the_closed_one_behind() {
    let (mut phone, _) = backed_up(false);
    phone.now += DAY;
    delete_all(&mut phone);
    phone.sync();
    phone.now -= DAY;
    phone.gets(ALICE, member(ALICE), "2", "since");
    turn_off(&mut phone);
    let key = turn_on(&mut phone);
    phone.sync();
    assert_eq!(phone.lines(ALICE), ["since"]);
    assert_eq!(comes_back(&phone.store, &key), ["since"]);
}

#[test]
fn a_store_emptied_during_a_sync_is_filled_by_the_next() {
    let (mut phone, key) = backed_up(false);
    phone.gets(ALICE, member(ALICE), "2", "later");
    let store = phone.store.clone();
    *phone.store.during_put.lock().unwrap() = Some(Box::new(move || {
        store.replace_copies(Vec::new());
        store.replace(Vec::new());
    }));
    phone.sync();
    assert!(phone.history.recovery_status().unwrap().needs_sync);
    phone.sync();
    assert_eq!(comes_back(&phone.store, &key), ["before", "later"]);
}
