// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Backing up under a recovery key, and restoring with nothing else. Each test
//! that holds for both runs with devices that share their history keys and with
//! devices that do not.

use sha2::{Digest, Sha256};

use super::*;

pub(super) const BOTH: [bool; 2] = [true, false];
pub(super) const DAY: i64 = 24 * 60 * MINUTE;

/// A device that has nothing but a store, as after every other was lost.
pub(super) fn new_device(store: &MemoryStore, shares_keys: bool, id: u8) -> Device {
    let mut device = Device::open(MemoryKeys::default(), store.clone(), id);
    device.shares_keys = shares_keys;
    device
}

/// Writes down a new recovery key and types it back.
pub(super) fn turn_on(device: &mut Device) -> RecoveryKey {
    device.now += 1_000;
    let now = device.now;
    let written_down = device.history.create_recovery_key(now).unwrap().to_text();
    let typed = RecoveryKey::parse(&written_down).unwrap();
    let shares_keys = device.shares_keys;
    device
        .history
        .confirm_recovery_key(&typed, shares_keys, now)
        .unwrap();
    typed
}

pub(super) fn turn_off(device: &mut Device) {
    device.now += 1_000;
    let (shares_keys, now) = (device.shares_keys, device.now);
    device.history.turn_off_recovery(shares_keys, now).unwrap();
}

pub(super) fn restore(
    device: &mut Device,
    key: &RecoveryKey,
) -> Result<HistoryBackup, HistoryError> {
    let now = device.now.max(*device.store.latest.lock().unwrap());
    device.now = now;
    let backup = device.syncer().restore_backup(key, now)?;
    while device.sync().more {}
    Ok(backup)
}

pub(super) fn refusal<T: std::fmt::Debug>(result: Result<T, HistoryError>) -> RecoveryError {
    match result {
        Err(HistoryError::Recovery(error)) => error,
        other => panic!("not refused: {other:?}"),
    }
}

pub(super) fn phase(device: &Device) -> RecoveryPhase {
    device.history.recovery_status().unwrap().phase
}

/// A phone with one message, backed up.
pub(super) fn backed_up(shares_keys: bool) -> (Device, RecoveryKey) {
    let mut phone = new_device(&MemoryStore::default(), shares_keys, 1);
    phone.gets(ALICE, member(ALICE), "1", "before");
    let key = turn_on(&mut phone);
    phone.sync();
    (phone, key)
}

#[test]
fn a_new_device_gets_everything_back_with_only_the_key() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        phone.gets(ALICE, member(ALICE), "2", "after");
        phone.gets_edit(ALICE, member(ALICE), "e", "2", "after, edited");
        phone.sync();
        let mut next = new_device(&phone.store, shares_keys, 2);
        let backup = restore(&mut next, &key).unwrap();
        assert_eq!(backup.backed_up_at_ms, Some(phone.now));
        assert_eq!(next.lines(ALICE), ["before", "after, edited"]);
        assert_eq!(phase(&next), RecoveryPhase::On);
    }
}

#[test]
fn a_restored_device_goes_on_backing_up_under_the_same_key() {
    for shares_keys in BOTH {
        let (phone, key) = backed_up(shares_keys);
        let mut second = new_device(&phone.store, shares_keys, 2);
        restore(&mut second, &key).unwrap();
        second.gets(ALICE, member(ALICE), "2", "on the second");
        second.sync();
        let mut third = new_device(&phone.store, shares_keys, 3);
        restore(&mut third, &key).unwrap();
        assert_eq!(third.lines(ALICE), ["before", "on the second"]);
    }
}

#[test]
fn nothing_is_sent_without_shared_keys_until_a_key_is_confirmed() {
    let mut phone = new_device(&MemoryStore::default(), false, 1);
    phone.gets(ALICE, member(ALICE), "1", "mine");
    phone.sync();
    phone.history.create_recovery_key(START).unwrap();
    phone.sync();
    assert!(phone.store.entries().is_empty() && phone.store.copies().is_empty());
    let status = phone.history.recovery_status().unwrap();
    assert!(status.awaits_confirmation);
    assert_eq!(status.phase, RecoveryPhase::Off);
}

#[test]
fn only_the_key_that_was_shown_last_is_confirmed() {
    let phone = new_device(&MemoryStore::default(), false, 1);
    let first = phone.history.create_recovery_key(START).unwrap();
    let second = phone.history.create_recovery_key(START).unwrap();
    let confirm = |key| phone.history.confirm_recovery_key(key, true, START);
    assert_eq!(refusal(confirm(&first)), RecoveryError::NotTheNewKey);
    confirm(&second).unwrap();
    assert_eq!(refusal(confirm(&second)), RecoveryError::NothingToConfirm);
}

#[test]
fn typing_mistakes_are_named_before_anything_happens() {
    let phone = new_device(&MemoryStore::default(), false, 1);
    let text = phone.history.create_recovery_key(START).unwrap().to_text();
    assert_eq!(text.len(), 56 + 13);
    assert!(text.split(' ').all(|group| group.len() == 4));
    let parse = |text: &str| RecoveryKey::parse(text).map(|key| key.to_text().to_string());
    assert_eq!(parse(&text).unwrap(), *text);
    assert_eq!(
        parse(&text.to_lowercase().replace(' ', "-")).unwrap(),
        *text
    );
    let sloppy = text.replace('0', "o").replace('1', "l");
    assert_eq!(parse(&sloppy).unwrap(), *text);

    let characters = 55;
    let short = &text[..text.len() - 1];
    assert_eq!(
        parse(short).unwrap_err(),
        RecoveryError::WrongLength { characters }
    );
    assert_eq!(
        parse(&format!("{}!{}", &text[..5], &text[6..])).unwrap_err(),
        RecoveryError::WrongCharacter {
            character: '!',
            group: 2
        }
    );
    for at in (0..text.len()).filter(|at| at % 5 != 4) {
        let other = if text.as_bytes()[at] == b'7' {
            "8"
        } else {
            "7"
        };
        let wrong = format!("{}{other}{}", &text[..at], &text[at + 1..]);
        assert_eq!(parse(&wrong).unwrap_err(), RecoveryError::Mistyped);
    }
}

#[test]
fn a_key_prints_nothing_of_itself() {
    let phone = new_device(&MemoryStore::default(), false, 1);
    let key = phone.history.create_recovery_key(START).unwrap();
    assert_eq!(format!("{key:?}"), "RecoveryKey(..)");
}

#[test]
fn the_format_of_a_key_never_changes() {
    let text = "000G 40R4 0M30 E209 185G R38E 1W81 24GK 2GAH C5RR 34D1 P70X 3RFR ZETS";
    let key = RecoveryKey::parse(text).unwrap();
    assert_eq!(*key.to_text(), text);
    let kept = Sha256::digest(key.setup(START).unwrap().to_secret_bytes());
    assert_eq!(
        data_encoding::HEXLOWER.encode(&kept),
        "11c1aaca936026b359ba73cdd18593634d815c90ef0d981883f92a7f9d4be4f4"
    );
}

#[test]
fn another_key_opens_nothing_and_changes_nothing() {
    for shares_keys in BOTH {
        let (phone, _) = backed_up(shares_keys);
        let other = turn_on(&mut new_device(&MemoryStore::default(), false, 9));
        let mut next = new_device(&phone.store, shares_keys, 2);
        assert_eq!(refusal(restore(&mut next, &other)), RecoveryError::WrongKey);
        assert_eq!(phase(&next), RecoveryPhase::Off);
        assert!(next.lines(ALICE).is_empty());

        let mut nowhere = new_device(&MemoryStore::default(), shares_keys, 3);
        assert_eq!(
            refusal(restore(&mut nowhere, &other)),
            RecoveryError::NoBackup
        );
    }
}

#[test]
fn several_devices_without_shared_keys_fill_one_backup() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    tablet.gets(BOB, member(BOB), "9", "only on the tablet");
    restore(&mut tablet, &key).unwrap();
    phone.gets(ALICE, member(ALICE), "2", "only on the phone");
    phone.sync();
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["before"], "devices share no history");
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(ALICE), ["before", "only on the phone"]);
    assert_eq!(next.lines(BOB), ["only on the tablet"]);
}

#[test]
fn what_was_deleted_stays_deleted_after_a_restore() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        let old_store = phone.store.copy_of();
        let gone = phone.gets(ALICE, member(ALICE), "2", "deleted by the user");
        phone.gets(ALICE, member(ALICE), "3", "deleted by its sender");
        phone.sync();
        phone.history.delete_for_me(&gone).unwrap();
        phone.gets_deletion(ALICE, member(ALICE), "3");
        phone.sync();
        let mut entries = old_store.entries();
        entries.extend(phone.store.entries());
        phone.store.replace(entries);
        let mut next = new_device(&phone.store, shares_keys, 2);
        restore(&mut next, &key).unwrap();
        assert_eq!(next.lines(ALICE), ["before", "-"]);
    }
}

#[test]
fn deleting_all_history_reaches_the_backup_of_every_device() {
    let (mut phone, key) = backed_up(false);
    let mut tablet = new_device(&phone.store, false, 2);
    tablet.gets(BOB, member(BOB), "9", "on the tablet");
    restore(&mut tablet, &key).unwrap();
    phone.now = tablet.now.max(phone.now) + 1_000;
    let now = phone.now;
    phone.history.delete_all(now).unwrap();
    phone.sync();
    tablet.now = now;
    tablet.gets(BOB, member(BOB), "10", "written since");
    tablet.sync();
    assert_eq!(tablet.lines(BOB), ["written since"]);
    assert!(tablet.lines(ALICE).is_empty());
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(BOB), ["written since"]);
    assert!(next.lines(ALICE).is_empty());
}

#[test]
fn an_old_backup_shows_its_date() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        let dated = phone.now;
        let old = phone.store.copy_of();
        phone.now += 30 * DAY;
        phone.gets(ALICE, member(ALICE), "2", "a month later");
        phone.sync();
        let mut next = new_device(&old, shares_keys, 2);
        let found = next.syncer().find_backup(&key, START + 400 * DAY).unwrap();
        assert_eq!(found.backed_up_at_ms, Some(dated));
        assert_eq!(phase(&next), RecoveryPhase::Off, "looking changes nothing");
    }
}

#[test]
fn the_date_moves_on_when_there_is_nothing_to_send() {
    let (mut phone, key) = backed_up(false);
    phone.now += DAY;
    phone.sync();
    let mut next = new_device(&phone.store, false, 2);
    let found = next.syncer().find_backup(&key, START + 400 * DAY).unwrap();
    assert_eq!(found.backed_up_at_ms, Some(phone.now));
    let copies = phone.store.copies();
    phone.now += MINUTE;
    phone.sync();
    assert!(phone.store.copies() == copies, "one copy a day is enough");
}

#[test]
fn a_changed_copy_does_not_open() {
    for shares_keys in BOTH {
        let (phone, key) = backed_up(shares_keys);
        let copy = phone.store.copies().remove(0);
        for at in (0..copy.bytes.len()).step_by(31) {
            let mut changed = copy.clone();
            changed.bytes[at] ^= 1;
            phone.store.replace_copies(vec![changed]);
            let mut next = new_device(&phone.store, shares_keys, 2);
            let refused = refusal(next.syncer().find_backup(&key, START + 400 * DAY));
            assert!(
                matches!(
                    refused,
                    RecoveryError::Damaged | RecoveryError::WrongKey | RecoveryError::NoBackup
                ),
                "byte {at}: {refused:?}"
            );
        }
    }
}

#[test]
fn a_store_that_lost_the_backup_gets_all_of_it_again() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        phone.store.replace_copies(Vec::new());
        if !shares_keys {
            phone.store.replace(Vec::new());
        }
        phone.sync();
        let mut next = new_device(&phone.store, shares_keys, 2);
        restore(&mut next, &key).unwrap();
        assert_eq!(next.lines(ALICE), ["before"]);
    }
}

#[test]
fn a_restored_device_never_writes_with_a_key_from_the_backup() {
    for shares_keys in BOTH {
        let (mut phone, key) = backed_up(shares_keys);
        phone.now += 100 * DAY;
        phone.rotate().unwrap();
        phone.sync();
        let known: Vec<_> = phone.syncer().ring().unwrap();
        let mut next = new_device(&phone.store, shares_keys, 2);
        restore(&mut next, &key).unwrap();
        next.gets(ALICE, member(ALICE), "2", "after the restore");
        next.sync();
        let mut removed = new_device(&MemoryStore::default(), true, 3);
        let done = removed
            .history
            .import(&phone.store.entries(), &known, HistoryOrigin::Store)
            .unwrap();
        assert!(done.waiting_for_keys);
        assert_eq!(removed.lines(ALICE), ["before"]);
    }
}

#[test]
fn an_app_that_starts_to_share_its_keys_keeps_its_backup() {
    let (mut phone, key) = backed_up(false);
    phone.shares_keys = true;
    phone.gets(ALICE, member(ALICE), "2", "shared now");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["before", "shared now"]);
    phone.shares_keys = false;
    phone.gets(ALICE, member(ALICE), "3", "and not any more");
    phone.sync();
    let mut next = new_device(&phone.store, false, 3);
    restore(&mut next, &key).unwrap();
    assert_eq!(
        next.lines(ALICE),
        ["before", "shared now", "and not any more"]
    );
}

#[test]
fn another_accounts_store_gets_a_backup_of_its_own() {
    let (mut phone, key) = backed_up(false);
    phone.store = MemoryStore::default();
    *phone.store.owner.lock().unwrap() = 7;
    phone.gets(ALICE, member(ALICE), "2", "after");
    assert!(matches!(phone.try_sync(), Err(HistoryError::OtherOwner)));
    phone.syncer().restart().unwrap();
    phone.sync();
    let mut next = new_device(&phone.store, false, 2);
    restore(&mut next, &key).unwrap();
    assert_eq!(next.lines(ALICE), ["before", "after"]);
}
