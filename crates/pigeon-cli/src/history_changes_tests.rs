// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::change::{MessageChange, EDIT_WINDOW_MS};
use pigeon_client::event::{ContactRef, EventBody};

use super::super::{Delivery, History, HistoryEntry};
use crate::test_support::{ada, attachment, history};

fn mallory() -> ContactRef {
    ContactRef {
        member_id: "cd".repeat(48),
        name: "Mallory".into(),
        conversation_id: "cd".repeat(48),
    }
}

fn received(from: ContactRef, id: &str, text: &str) -> EventBody {
    EventBody::Message {
        from,
        message_id: id.into(),
        text: text.into(),
        request: false,
        sent_at_ms: 0,
        reply_quote: None,
        attachments: Vec::new(),
        link_preview: None,
    }
}

fn edited(from: ContactRef, id: &str, text: &str) -> EventBody {
    EventBody::MessageEdited {
        from,
        edit_id: format!("edit-{text}"),
        message_id: id.into(),
        text: text.into(),
    }
}

fn text_of(history: &History, id: &str) -> HistoryEntry {
    history
        .of(&ada().member_id)
        .iter()
        .find(|entry| entry.id == id)
        .unwrap()
        .clone()
}

#[test]
fn an_edit_from_the_sender_replaces_the_text_and_keeps_the_earlier_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&received(ada(), "m1", "at 5"));

    assert!(history.apply(&edited(ada(), "m1", "at 6")));
    assert!(
        !history.apply(&edited(ada(), "m1", "at 6")),
        "a redelivered edit changes nothing"
    );

    let entry = text_of(&history, "m1");
    assert_eq!(
        (entry.text.as_str(), entry.edits.as_slice()),
        ("at 6", &["at 5".to_string()][..])
    );
}

#[test]
fn an_edit_from_anyone_but_the_sender_is_ignored_even_naming_the_sender() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&received(ada(), "m1", "the code is 1234"));

    assert!(!history.apply(&edited(mallory(), "m1", &ada().member_id)));
    assert!(!history.apply(&EventBody::MessageDeleted {
        from: mallory(),
        deletion_id: "d1".into(),
        message_id: "m1".into(),
    }));

    assert_eq!(text_of(&history, "m1").text, "the code is 1234");
}

#[test]
fn an_edit_after_fifteen_minutes_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&received(ada(), "m1", "at 5"));
    let late = text_of(&history, "m1").at_ms + EDIT_WINDOW_MS as i64 + 1;

    assert!(!history.apply_edit(&ada().member_id, "m1", "at 6", late));
}

#[test]
fn at_most_twenty_earlier_versions_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&received(ada(), "m1", "v0"));
    for version in 1..=25 {
        history.apply(&edited(ada(), "m1", &format!("v{version}")));
    }

    let entry = text_of(&history, "m1");
    assert_eq!(entry.edits.len(), 20);
    assert_eq!(
        (entry.edits[0].as_str(), entry.text.as_str()),
        ("v5", "v25")
    );
}

#[test]
fn a_delete_drops_the_text_versions_and_attachments_and_ends_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&EventBody::Message {
        from: ada(),
        message_id: "m1".into(),
        text: "look".into(),
        request: false,
        sent_at_ms: 0,
        reply_quote: None,
        attachments: vec![attachment("photo.jpg", "image/jpeg", 10)],
        link_preview: None,
    });
    history.apply(&edited(ada(), "m1", "look at this"));

    assert!(history.apply(&EventBody::MessageDeleted {
        from: ada(),
        deletion_id: "d1".into(),
        message_id: "m1".into(),
    }));
    assert!(!history.apply(&edited(ada(), "m1", "back")));

    let entry = text_of(&history, "m1");
    assert!(entry.deleted && entry.text.is_empty() && entry.edits.is_empty());
    assert!(entry.attachments.is_empty());
}

#[test]
fn read_receipts_mark_sent_messages_read_unless_turned_off_for_the_chat() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    let ada = ada();
    history
        .record(
            &ada.member_id,
            HistoryEntry::message("m1".into(), true, "hi".into()),
        )
        .unwrap();
    let read = EventBody::Read {
        by: ada.clone(),
        receipt_id: "r1".into(),
        message_ids: vec!["m1".into()],
    };

    history.set_receipts(&ada.member_id, false).unwrap();
    assert!(!history.apply(&read));
    history.set_receipts(&ada.member_id, true).unwrap();
    assert!(history.apply(&read));
    history.save().unwrap();

    let reopened = History::open(history.vault.clone()).unwrap();
    assert_eq!(
        reopened.of(&ada.member_id)[0].delivery,
        Some(Delivery::Read)
    );
    assert!(reopened.receipts_on(&ada.member_id));
}

#[test]
fn received_messages_are_taken_for_a_read_receipt_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history.apply(&received(ada(), "m1", "one"));
    history.apply(&received(ada(), "m2", "two"));

    assert_eq!(history.take_unseen(&ada().member_id).unwrap(), ["m1", "m2"]);
    assert!(history.take_unseen(&ada().member_id).unwrap().is_empty());
}

#[test]
fn this_user_may_edit_their_message_only_inside_the_window() {
    let me = "ef".repeat(48);
    let entry = HistoryEntry::message("m1".into(), true, "hi".into());
    let edit = MessageChange::Edit { empty_text: false };

    assert_eq!(History::may_change(&entry, &me, edit, entry.at_ms), Ok(()));
    assert!(
        History::may_change(&entry, &me, edit, entry.at_ms + EDIT_WINDOW_MS as i64 + 1).is_err()
    );
}
