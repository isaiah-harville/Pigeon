// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::test_support::{ada, attachment, history};

fn received(id: &str, attachments: Vec<Attachment>) -> EventBody {
    EventBody::Message {
        from: ada(),
        message_id: id.into(),
        text: String::new(),
        request: false,
        attachments,
        link_preview: None,
    }
}

#[test]
fn received_attachments_survive_sealing_and_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    let photo = attachment("photo.jpg", "image/jpeg", 2_000_000);
    let notes = attachment("notes.pdf", "application/pdf", 10);
    assert!(history.apply(&received("m1", vec![photo.clone(), notes.clone()])));
    history.save().unwrap();

    let reopened = History::open(history.vault.clone()).unwrap();

    assert_eq!(reopened.of(&ada().member_id)[0].attachments, [photo, notes]);
}

#[test]
fn a_sealed_entry_without_attachments_stays_readable() {
    let dir = tempfile::tempdir().unwrap();
    let history = history(dir.path());
    let old = format!(
        r#"{{"history":{{"{}":[{{"id":"m1","mine":false,"text":"hi","at_ms":1}}]}}}}"#,
        ada().member_id
    );
    history.vault.store(LABEL, old.as_bytes()).unwrap();

    let reopened = History::open(history.vault.clone()).unwrap();

    assert!(reopened.of(&ada().member_id)[0].attachments.is_empty());
}

#[test]
fn only_received_attachments_are_numbered_in_arrival_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    let (a, b, c, d) = (
        attachment("a.txt", "text/plain", 1),
        attachment("b.txt", "text/plain", 2),
        attachment("c.txt", "text/plain", 3),
        attachment("d.txt", "text/plain", 4),
    );
    history.apply(&received("m1", vec![a.clone()]));
    history.push(
        &ada().member_id,
        HistoryEntry::message("m2".into(), true, String::new()).with_attachments(vec![b]),
    );
    history.apply(&received("m3", vec![c.clone(), d.clone()]));

    let member = ada().member_id;
    assert_eq!(history.received_attachment(&member, 0), None);
    assert_eq!(history.received_attachment(&member, 1), Some(&a));
    assert_eq!(history.received_attachment(&member, 2), Some(&c));
    assert_eq!(history.received_attachment(&member, 3), Some(&d));
    assert_eq!(history.received_attachment(&member, 4), None);
}

#[test]
fn a_redelivered_message_is_recorded_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    let body = EventBody::Message {
        from: ada(),
        message_id: "m1".into(),
        text: "hi".into(),
        request: false,
        attachments: Vec::new(),
        link_preview: None,
    };
    assert!(history.apply(&body));
    assert!(!history.apply(&body));
    assert_eq!(history.of(&ada().member_id).len(), 1);
}

#[test]
fn a_sent_mark_never_lowers_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history
        .record(
            &ada().member_id,
            HistoryEntry::message("m1".into(), true, "hi".into()),
        )
        .unwrap();
    let delivered = EventBody::Delivered {
        to: ada(),
        message_id: "m1".into(),
    };
    assert!(history.apply(&delivered));
    assert!(!history.apply(&delivered));
    assert!(!history.apply(&EventBody::Sent {
        message_id: "m1".into()
    }));
    assert_eq!(
        history.of(&ada().member_id)[0].delivery,
        Some(Delivery::Delivered)
    );
    assert!(!history.apply(&EventBody::Sent {
        message_id: "a receipt".into()
    }));
}

#[test]
fn history_sealed_under_the_legacy_label_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut history = history(dir.path());
    history
        .record(
            &ada().member_id,
            HistoryEntry::message("m1".into(), true, "old".into()),
        )
        .unwrap();
    let bytes = history.vault.load(LABEL).unwrap().unwrap();
    history.vault.store(LEGACY_LABEL, &bytes).unwrap();
    std::fs::remove_file(dir.path().join("history.sealed")).unwrap();

    let reopened = History::open(history.vault.clone()).unwrap();
    assert_eq!(reopened.of(&ada().member_id)[0].text, "old");
}
