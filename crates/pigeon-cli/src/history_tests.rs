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
        sent_at_ms: 0,
        reply_quote: None,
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
fn an_unreadable_history_says_where_and_quotes_no_message() {
    let dir = tempfile::tempdir().unwrap();
    let history = history(dir.path());
    history
        .vault
        .store(LABEL, br#"{"history":"a private message"}"#)
        .unwrap();

    let error = History::open(history.vault.clone()).err().unwrap();

    assert_eq!(error.to_string(), "vault file is corrupt: message history");
    assert!(!format!("{error:?}").contains("private"));
    let place = error.downcast_ref::<UnreadableHistory>().unwrap();
    assert_eq!((place.line, place.column), (1, 30));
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
        sent_at_ms: 0,
        reply_quote: None,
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

/// Carries every pending frame from one client to the other.
fn carry(from: &Mutex<Client>, to: &Mutex<Client>) {
    use base64::Engine as _;
    let deposits = from.lock().unwrap().pending_deposits().unwrap();
    for deposit in deposits {
        let frame = base64::engine::general_purpose::STANDARD
            .decode(&deposit.frame)
            .unwrap();
        to.lock().unwrap().receive(&frame);
        from.lock().unwrap().deposit_confirmed(&deposit.item_id);
    }
}

#[test]
fn a_message_whose_history_write_failed_is_recorded_before_it_is_acknowledged() {
    let dirs = [(); 4].map(|_| tempfile::tempdir().unwrap());
    let user = |dir: &tempfile::TempDir, name: &str| {
        let vault = Vault::create(dir.path(), "pw", crate::test_support::CHEAP).unwrap();
        let relay = format!("wss://{name}.relay.example/ws");
        Mutex::new(Client::create(Arc::new(vault), name, vec![relay]).unwrap())
    };
    let (alice, bob) = (user(&dirs[0], "Alice"), user(&dirs[1], "Bob"));
    let card =
        |of: &Mutex<Client>| pigeon_client::card::qr_payload(&of.lock().unwrap().card().unwrap());
    let (alice_card, bob_card) = (card(&alice), card(&bob));
    let to_bob = alice.lock().unwrap().add_contact(&bob_card, true).unwrap();
    let to_alice = bob.lock().unwrap().add_contact(&alice_card, true).unwrap();
    let mut alices = history(dirs[2].path());
    let mut bobs = history(dirs[3].path());
    for _ in 0..4 {
        carry(&alice, &bob);
        carry(&bob, &alice);
        alices.drain(&alice, |_, _| {}).unwrap();
        bobs.drain(&bob, |_, _| {}).unwrap();
    }
    alice.lock().unwrap().send_text(&to_bob, "keep me").unwrap();
    carry(&alice, &bob);

    let next = dirs[3].path().join("history.tmp");
    std::fs::create_dir(&next).unwrap();
    assert!(bobs.drain(&bob, |_, _| {}).is_err());
    std::fs::remove_dir(&next).unwrap();
    let mut shown = 0;
    bobs.drain(&bob, |_, _| shown += 1).unwrap();

    let reopened = History::open(bobs.vault.clone()).unwrap();
    let texts: Vec<_> = reopened
        .of(&to_alice.member_id)
        .iter()
        .map(|e| &e.text)
        .collect();
    assert_eq!(texts, ["keep me"]);
    assert_eq!(shown, 1);
}
