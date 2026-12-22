// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a store that lies can and cannot do. The cases it wins are written
//! down in `docs/design/multi-device-history.md`.

use super::*;

/// A phone with three messages in the store, and a new tablet.
fn world() -> (Device, Device) {
    let mut phone = Device::first();
    for id in ["1", "2", "3"] {
        phone.gets(ALICE, member(ALICE), id, id);
    }
    phone.sync();
    let tablet = Device::beside(&phone, 2);
    (phone, tablet)
}

#[test]
fn entries_swapped_between_names_or_keys_do_not_open() {
    let (phone, mut tablet) = world();
    let mut entries = phone.store.entries();
    let first = entries[0].name;
    entries[0].name = entries[1].name;
    entries[1].name = first;
    entries[2].key_id = HistoryKeyId([9; 16]);
    phone.store.replace(entries);
    let done = tablet.sync();
    assert_eq!((done.imported, done.refused), (0, 2));
    assert!(done.waiting_for_keys, "a changed key id is an unknown key");
    assert!(tablet.lines(ALICE).is_empty());
}

#[test]
fn reordered_and_repeated_entries_change_nothing() {
    let (phone, mut tablet) = world();
    let mut entries = phone.store.entries();
    entries.reverse();
    entries.extend(entries.clone());
    phone.store.replace(entries);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["1", "2", "3"]);
}

#[test]
fn a_replayed_entry_does_not_undo_a_deletion_this_device_knows() {
    let (mut phone, mut tablet) = world();
    let old = phone.store.entries();
    tablet.sync();
    let message = MessageRef::direct(member(ALICE), "2");
    phone.history.delete_for_me(&message).unwrap();
    phone.sync();
    tablet.sync();
    phone.store.put(&old).unwrap();
    for device in [&mut phone, &mut tablet] {
        device.sync();
        assert_eq!(device.lines(ALICE), ["1", "3"]);
    }
}

#[test]
fn a_replayed_read_mark_does_not_move_back_on_a_device_that_saw_the_newer() {
    let (mut phone, _) = world();
    let read = |device: &Device| device.history.read_up_to_ms(&chat_with(ALICE)).unwrap();
    phone
        .history
        .mark_read([MessageRef::direct(member(ALICE), "1")])
        .unwrap();
    phone.sync();
    let old = phone.store.entries();
    phone
        .history
        .mark_read([MessageRef::direct(member(ALICE), "3")])
        .unwrap();
    phone.sync();
    let newest = read(&phone);
    phone.store.replace(old);
    phone.sync();
    assert_eq!(read(&phone), newest);
}

#[test]
fn a_store_that_loses_entries_deletes_nothing_from_a_device() {
    let (mut phone, _) = world();
    phone.store.replace(Vec::new());
    phone.sync();
    assert_eq!(phone.lines(ALICE), ["1", "2", "3"]);
}

/// The gap: with the marker withheld, a new device cannot know of it.
#[test]
fn a_new_device_shows_a_deleted_message_when_the_store_hides_the_marker() {
    let (mut phone, mut tablet) = world();
    let old = phone.store.entries();
    phone
        .history
        .delete_for_me(&MessageRef::direct(member(ALICE), "2"))
        .unwrap();
    phone.sync();
    phone.store.replace(old);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["1", "2", "3"]);
}

#[test]
fn rows_moved_or_changed_in_the_local_file_do_not_open() {
    let (phone, _) = world();
    let db = rusqlite::Connection::open(&phone.path).unwrap();
    db.execute_batch(
        "UPDATE entries SET bytes = (SELECT bytes FROM entries WHERE rowid = 1) WHERE rowid = 2;
         UPDATE entries SET day = zeroblob(16) WHERE rowid = 3;",
    )
    .unwrap();
    assert_eq!(phone.lines(ALICE), ["1"]);
}

#[test]
fn a_database_from_another_vault_is_refused_and_kept() {
    let (phone, _) = world();
    let opened = History::open_at(&phone.path, &[99; 32], phone.me());
    assert!(matches!(opened, Err(HistoryError::Corrupt(_))));
    assert_eq!(phone.lines(ALICE).len(), 3);
}
