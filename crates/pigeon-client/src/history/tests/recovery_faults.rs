// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A device that stops at every single call to the store. It must finish later,
//! and no moment may leave the user without a key that works.

use super::recovery::{new_device, restore, turn_off, turn_on};
use super::*;

/// Fails the sync at its first call, then at its second, and so on, with a
/// restart each time, and runs `check` after each failure.
fn sync_with_every_fault(device: &mut Device, mut check: impl FnMut(&Device)) {
    for calls in 0.. {
        *device.store.fail_after.lock().unwrap() = Some(calls);
        let done = device.try_sync();
        *device.store.fail_after.lock().unwrap() = None;
        device.restart();
        check(device);
        if done.is_ok_and(|done| !done.more) {
            return;
        }
        assert!(calls < 200, "the sync never ends");
    }
}

fn restored(store: &MemoryStore, shares_keys: bool, key: &RecoveryKey) -> Option<Vec<String>> {
    let mut next = new_device(&store.copy_of(), shares_keys, 9);
    restore(&mut next, key).ok()?;
    Some(next.lines(ALICE))
}

#[test]
fn turning_on_survives_every_fault() {
    for shares_keys in [true, false] {
        let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
        phone.gets(ALICE, member(ALICE), "1", "before");
        let key = turn_on(&mut phone);
        sync_with_every_fault(&mut phone, |_| ());
        assert_eq!(
            restored(&phone.store, shares_keys, &key).unwrap(),
            ["before"]
        );
    }
}

#[test]
fn a_replacement_always_leaves_a_key_that_works() {
    for shares_keys in [true, false] {
        let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
        phone.gets(ALICE, member(ALICE), "1", "before");
        let old = turn_on(&mut phone);
        phone.sync();
        let new = turn_on(&mut phone);
        phone.gets(ALICE, member(ALICE), "2", "after");
        sync_with_every_fault(&mut phone, |phone| {
            let opened = restored(&phone.store, shares_keys, &old)
                .or_else(|| restored(&phone.store, shares_keys, &new))
                .expect("neither key works");
            assert_eq!(opened[0], "before");
        });
        assert!(restored(&phone.store, shares_keys, &old).is_none());
        assert_eq!(
            restored(&phone.store, shares_keys, &new).unwrap(),
            ["before", "after"]
        );
    }
}

#[test]
fn turning_off_survives_every_fault() {
    for shares_keys in [true, false] {
        let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
        phone.gets(ALICE, member(ALICE), "1", "before");
        turn_on(&mut phone);
        phone.sync();
        turn_off(&mut phone);
        sync_with_every_fault(&mut phone, |_| ());
        assert_eq!(phone.store.copies().len(), 1);
        assert_eq!(phone.store.entries().is_empty(), !shares_keys);
    }
}

/// The other device started a new backup after this one emptied the store and
/// before it could note that.
#[test]
fn turning_off_empties_the_store_only_once() {
    for calls in 0..12 {
        let mut phone = new_device(&MemoryStore::default(), false, 1);
        phone.gets(ALICE, member(ALICE), "1", "before");
        let old = turn_on(&mut phone);
        phone.sync();
        let mut tablet = new_device(&phone.store, false, 2);
        restore(&mut tablet, &old).unwrap();
        turn_off(&mut phone);
        *phone.store.fail_after.lock().unwrap() = Some(calls);
        let _ = phone.try_sync();
        *phone.store.fail_after.lock().unwrap() = None;
        let new = turn_on(&mut tablet);
        tablet.sync();
        phone.sync();
        tablet.sync();
        let back = restored(&phone.store, false, &new);
        assert_eq!(back.unwrap(), ["before"], "stopped after {calls} calls");
    }
}

#[test]
fn a_restore_survives_every_fault() {
    for shares_keys in [true, false] {
        let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
        let texts: Vec<String> = (0..20).map(|n| format!("text {n}")).collect();
        for text in &texts {
            phone.gets(ALICE, member(ALICE), text, text);
        }
        let key = turn_on(&mut phone);
        phone.sync();
        let mut next = new_device(&phone.store, shares_keys, 2);
        for calls in 0.. {
            *next.store.fail_after.lock().unwrap() = Some(calls);
            let now = next.now;
            let found = next.syncer().restore_backup(&key, now);
            *next.store.fail_after.lock().unwrap() = None;
            next.restart();
            if found.is_ok() {
                break;
            }
        }
        sync_with_every_fault(&mut next, |_| ());
        assert_eq!(next.lines(ALICE), texts);
        assert_eq!(restored(&phone.store, shares_keys, &key).unwrap(), texts);
    }
}

#[test]
fn deleting_all_history_survives_every_fault() {
    for shares_keys in [true, false] {
        let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
        phone.gets(ALICE, member(ALICE), "1", "deleted");
        let key = turn_on(&mut phone);
        phone.sync();
        phone.now += MINUTE;
        phone.history.delete_all(phone.now).unwrap();
        phone.gets(ALICE, member(ALICE), "2", "written since");
        sync_with_every_fault(&mut phone, |_| ());
        assert_eq!(
            restored(&phone.store, shares_keys, &key).unwrap(),
            ["written since"]
        );
    }
}
