// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Replacing a recovery key, turning the backup off, and what the user's other
//! devices hear of it.

use super::recovery::*;
use super::*;

#[test]
fn a_replaced_key_opens_nothing_sealed_later() {
    for shares_keys in BOTH {
        let (mut phone, old) = backed_up(shares_keys);
        let taken_before = phone.store.copy_of();
        let new = turn_on(&mut phone);
        phone.sync();
        phone.gets(ALICE, member(ALICE), "2", "after");
        phone.sync();
        assert!(!phone.history.recovery_status().unwrap().needs_sync);

        let mut next = new_device(&phone.store, shares_keys, 2);
        let refused = refusal(restore(&mut next, &old));
        assert!(matches!(refused, RecoveryError::Replaced { .. }));
        restore(&mut next, &new).unwrap();
        assert_eq!(next.lines(ALICE), ["before", "after"]);

        let mut thief = new_device(&phone.store.copy_of(), shares_keys, 3);
        thief.store.replace_copies(taken_before.copies());
        restore(&mut thief, &old).unwrap();
        assert_eq!(thief.lines(ALICE), ["before"]);
    }
}

#[test]
fn devices_that_share_keys_follow_a_replacement_by_themselves() {
    let (mut phone, old) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let new = turn_on(&mut phone);
    phone.sync();
    tablet.keys.arrive();
    tablet.gets(ALICE, member(ALICE), "2", "on the tablet");
    tablet.sync();
    assert_eq!(phase(&tablet), RecoveryPhase::On);
    let mut next = new_device(&phone.store, true, 3);
    assert!(matches!(
        refusal(restore(&mut next, &old)),
        RecoveryError::Replaced { .. }
    ));
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["before", "on the tablet"]);
}

/// A platform's key store can bring the new history key before it brings the
/// new recovery key.
#[test]
fn a_new_history_key_is_never_sealed_to_a_closed_recovery_key() {
    let (mut phone, old) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    turn_on(&mut phone);
    phone.sync();
    phone.gets(ALICE, member(ALICE), "2", "after");
    phone.sync();
    tablet.keys.keys_arrive();
    tablet.gets(ALICE, member(ALICE), "3", "on the tablet");
    tablet.sync();
    let notices = phone.store.copies();
    let mut thief = new_device(&phone.store.copy_of(), true, 3);
    thief.store.replace_copies(
        notices
            .into_iter()
            .filter(|copy| copy.name != old.setup(0).unwrap().id())
            .collect(),
    );
    assert_eq!(refusal(restore(&mut thief, &old)), RecoveryError::WrongKey);
}

#[test]
fn a_device_without_shared_keys_asks_for_the_new_key_after_a_replacement() {
    let (mut phone, old) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &old).unwrap();
    let new = turn_on(&mut phone);
    phone.sync();
    tablet.gets(ALICE, member(ALICE), "2", "on the tablet");
    let written = phone.store.writes();
    tablet.sync();
    assert!(matches!(
        phase(&tablet),
        RecoveryPhase::ReplacedElsewhere { .. }
    ));
    assert_eq!(phone.store.writes(), written);
    restore(&mut tablet, &new).unwrap();
    assert_eq!(phase(&tablet), RecoveryPhase::On);
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["before", "on the tablet"]);
}

#[test]
fn turning_off_deletes_the_backup() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        turn_off(&mut phone);
        assert_eq!(phase(&phone), RecoveryPhase::Off);
        assert!(phone.history.recovery_status().unwrap().needs_sync);
        phone.sync();
        assert!(!phone.history.recovery_status().unwrap().needs_sync);
        assert_eq!(phone.store.copies().len(), 1, "only the notice is left");
        assert_eq!(phone.store.entries().is_empty(), !shares_keys);
        assert_eq!(phone.lines(ALICE), ["before"]);
        let mut next = new_device(&phone.store, shares_keys, 2);
        let refused = refusal(restore(&mut next, &key));
        assert!(matches!(refused, RecoveryError::TurnedOff { .. }));
    }
}

#[test]
fn turning_it_on_again_backs_up_everything_again() {
    for shares_keys in BOTH {
        let (mut phone, _) = backed_up(shares_keys);
        turn_off(&mut phone);
        phone.sync();
        phone.gets(ALICE, member(ALICE), "2", "while off");
        phone.sync();
        let key = turn_on(&mut phone);
        phone.sync();
        let mut next = new_device(&phone.store, shares_keys, 2);
        restore(&mut next, &key).unwrap();
        assert_eq!(next.lines(ALICE), ["before", "while off"]);
    }
}

#[test]
fn another_device_hears_that_the_backup_was_turned_off() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &key).unwrap();
    turn_off(&mut phone);
    phone.sync();
    tablet.gets(ALICE, member(ALICE), "2", "later");
    tablet.sync();
    assert!(matches!(
        phase(&tablet),
        RecoveryPhase::TurnedOffElsewhere { .. }
    ));
    assert!(phone.store.entries().is_empty());
}

#[test]
fn turning_off_spares_the_backup_another_device_made_since() {
    let (mut phone, old) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &old).unwrap();
    let new = turn_on(&mut tablet);
    tablet.sync();
    turn_off(&mut phone);
    phone.sync();
    assert!(matches!(
        phase(&phone),
        RecoveryPhase::ReplacedElsewhere { .. }
    ));
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &new).unwrap();
    assert_eq!(next.lines(ALICE), ["before"]);
}

#[test]
fn a_device_that_shares_keys_hears_it_too_and_keeps_syncing() {
    let (mut phone, _) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    turn_off(&mut phone);
    phone.sync();
    tablet.gets(ALICE, member(ALICE), "2", "later");
    tablet.sync();
    phone.keys.arrive();
    phone.sync();
    assert!(matches!(
        phase(&tablet),
        RecoveryPhase::TurnedOffElsewhere { .. }
    ));
    assert_eq!(phone.store.copies().len(), 1);
    assert_eq!(phone.lines(ALICE), ["before", "later"]);
}

#[test]
fn rotation_keeps_the_recovery_key() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        phone.now += 1_000;
        phone.rotate().unwrap();
        phone.gets(ALICE, member(ALICE), "2", "after a device left");
        phone.sync();
        let mut next = new_device(&phone.store, shares_keys, 2);
        restore(&mut next, &key).unwrap();
        assert_eq!(next.lines(ALICE), ["before", "after a device left"]);
    }
}

#[test]
fn two_keys_made_at_once_leave_the_newest() {
    let (mut phone, _) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let first = turn_on(&mut phone);
    tablet.now = phone.now + 5_000;
    let second = turn_on(&mut tablet);
    phone.sync();
    tablet.sync();
    let store = phone.store.clone();
    settle(&mut [phone, tablet]);
    let mut next = new_device(&store, true, 3);
    assert!(matches!(
        refusal(restore(&mut next, &first)),
        RecoveryError::Replaced { .. }
    ));
    restore(&mut next, &second).unwrap();
    assert_eq!(next.lines(ALICE), ["before"]);
}

/// What someone reads who has an old key, and every copy the store ever held.
fn stolen(store: &MemoryStore, shares_keys: bool, old: &RecoveryKey) -> Vec<String> {
    let taken = store.copy_of();
    let ever = store.ever.lock().unwrap().clone();
    let copies = ever.into_iter().filter(RecoveryCopy::is_backup);
    let named = copies.zip(0u128..).map(|(copy, name)| RecoveryCopy {
        name: name.to_be_bytes(),
        ..copy
    });
    taken.replace_copies(named.collect());
    let mut thief = new_device(&taken, shares_keys, 90);
    restore(&mut thief, old).unwrap();
    thief.lines(ALICE)
}

#[test]
fn a_device_that_hears_of_a_replacement_first_writes_with_a_new_key() {
    let (mut phone, old) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    turn_on(&mut phone);
    phone.sync();
    tablet.gets(ALICE, member(ALICE), "2", "after");
    tablet.sync();
    assert_eq!(stolen(&phone.store, true, &old), ["before"]);
}

#[test]
fn two_first_keys_leave_the_older_one_nothing_new() {
    let mut phone = new_device(&MemoryStore::default(), true, 1);
    phone.gets(ALICE, member(ALICE), "1", "before");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    let first = turn_on(&mut phone);
    phone.sync();
    tablet.now = phone.now + 5_000;
    turn_on(&mut tablet);
    let mut devices = [phone, tablet];
    settle(&mut devices);
    devices[0].gets(ALICE, member(ALICE), "2", "after");
    settle(&mut devices);
    assert_eq!(stolen(&devices[0].store, true, &first), ["before"]);
}

#[test]
fn a_key_made_after_another_device_replaced_one_opens_with_a_new_history_key() {
    let (mut phone, old) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &old).unwrap();
    turn_on(&mut phone);
    phone.sync();
    tablet.sync();
    turn_on(&mut tablet);
    tablet.gets(ALICE, member(ALICE), "2", "after");
    tablet.sync();
    assert_eq!(stolen(&phone.store, false, &old), ["before"]);
}

#[test]
fn typing_the_new_key_works_before_the_device_heard_of_the_replacement() {
    let (mut phone, old) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    restore(&mut tablet, &old).unwrap();
    let new = turn_on(&mut phone);
    phone.sync();
    restore(&mut tablet, &new).unwrap();
    assert_eq!(phase(&tablet), RecoveryPhase::On);
    tablet.gets(ALICE, member(ALICE), "2", "after");
    tablet.sync();
    assert_eq!(stolen(&phone.store, false, &old), ["before"]);
}

#[test]
fn a_key_confirmed_after_another_device_made_one_is_the_newer() {
    let (mut phone, _) = backed_up(true);
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let shown = phone.history.create_recovery_key(phone.now).unwrap();
    tablet.now = phone.now + MINUTE;
    turn_on(&mut tablet);
    tablet.sync();
    phone.now = tablet.now;
    phone.keys.arrive();
    phone.sync();
    let replaced = phone.history.recovery_status().unwrap().made_at_ms;
    phone
        .history
        .confirm_recovery_key(&shown, true, phone.now)
        .unwrap();
    let confirmed = phone.history.recovery_status().unwrap().made_at_ms;
    assert!(confirmed > replaced);
}
