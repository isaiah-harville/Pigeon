// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host files beside its chats.

use super::*;

fn note(chat: u8, id: &str, bytes: &[u8]) -> HistoryNote {
    HistoryNote {
        conversation: chat_with(chat),
        id: id.into(),
        bytes: bytes.into(),
    }
}

#[test]
fn notes_are_replaced_by_id_and_survive_a_restart() {
    let mut phone = Device::first();
    phone
        .history
        .change_notes(
            &[
                note(ALICE, "1", b"sending"),
                note(ALICE, "2", b"draft"),
                note(BOB, "1", b"theirs"),
            ],
            &[],
        )
        .unwrap();
    phone
        .history
        .change_notes(
            &[note(ALICE, "1", b"sent")],
            &[(chat_with(ALICE), "2".into())],
        )
        .unwrap();
    phone.restart();
    assert_eq!(
        phone.history.notes().unwrap(),
        [note(ALICE, "1", b"sent"), note(BOB, "1", b"theirs")]
    );
}

#[test]
fn clearing_a_chat_takes_its_notes_and_deleting_all_takes_every_note() {
    let mut phone = Device::first();
    phone
        .history
        .change_notes(&[note(ALICE, "1", b"a"), note(BOB, "1", b"b")], &[])
        .unwrap();
    phone.history.clear(&chat_with(ALICE)).unwrap();
    assert_eq!(phone.history.notes().unwrap(), [note(BOB, "1", b"b")]);
    phone.history.delete_all(START).unwrap();
    assert!(phone.history.notes().unwrap().is_empty());
}

#[test]
fn a_note_stays_on_this_device_and_is_sealed_there() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "hello");
    phone
        .history
        .change_notes(&[note(ALICE, "1", b"a readable secret")], &[])
        .unwrap();
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["hello"]);
    assert!(tablet.history.notes().unwrap().is_empty());
    for file in std::fs::read_dir(phone.dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(8).any(|part| part == b"readable"));
    }
}

#[test]
fn a_damaged_note_is_missing_and_hides_no_other() {
    let mut phone = Device::first();
    phone
        .history
        .change_notes(&[note(ALICE, "1", b"a"), note(ALICE, "2", b"b")], &[])
        .unwrap();
    phone
        .history
        .db
        .execute("UPDATE notes SET bytes = x'00' WHERE rowid = 1", [])
        .unwrap();
    assert_eq!(phone.history.notes().unwrap(), [note(ALICE, "2", b"b")]);
}
