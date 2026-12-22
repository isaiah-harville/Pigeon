// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A send a crash interrupted is asked for again under the host's own id and
//! goes out once.

use pigeon_core::SigningKeypair;

use super::coordinator::create_group;
use super::*;

const ID: &str = "6F9619FF-8B86-4D01-B42D-00CF4FC964FF";
const EDIT: &str = "7F9619FF-8B86-4D01-B42D-00CF4FC964FF";

#[test]
fn a_text_sent_again_after_a_crash_is_one_message() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("bob").unwrap();
    assert_eq!(
        alice
            .send_message(&to_bob, &"once".into(), None, Some(ID))
            .unwrap(),
        ID
    );
    drop(alice);

    let mut alice = reopen(a_dir.path());
    assert_eq!(
        alice
            .send_message(&to_bob, &"once".into(), None, Some(ID))
            .unwrap(),
        ID
    );
    alice.edit_text(&to_bob, ID, "edited", Some(EDIT)).unwrap();
    drop(alice);
    let mut alice = reopen(a_dir.path());
    alice.edit_text(&to_bob, ID, "edited", Some(EDIT)).unwrap();

    let bodies = settle(&mut alice, &mut bob);
    let texts: Vec<_> = bodies.iter().filter_map(message).collect();
    assert_eq!(texts, [("Alice", "once", false)]);
    let edits = bodies
        .iter()
        .filter(|body| matches!(body, EventBody::MessageEdited { edit_id, .. } if edit_id == EDIT))
        .count();
    assert_eq!(edits, 1);
}

#[test]
fn an_introduction_sent_again_under_its_id_is_not_refused() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let to_bob = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), false)
        .unwrap();
    alice
        .send_message(&to_bob, &"hi".into(), None, Some(ID))
        .unwrap();
    drop(alice);
    let mut alice = reopen(a_dir.path());
    assert_eq!(
        alice
            .send_message(&to_bob, &"hi".into(), None, Some(ID))
            .unwrap(),
        ID
    );
    let another = alice.send_text(&to_bob, "and another");
    assert!(matches!(another, Err(ClientError::NotAllowed(_))));
}

#[test]
fn a_group_text_sent_again_after_a_crash_answers_with_the_same_message_id() {
    for noted in [true, false] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
        let key = SigningKeypair::from_seed(&[0x61; 32]);
        let (group, _) = create_group(&mut alice, &mut [&mut bob], &key);
        let group = hex::encode(group);
        let id = alice
            .send_group_message(&group, &"once".into(), None, Some(ID))
            .unwrap();
        if !noted {
            alice.directory.group_sends.clear();
            alice.save().unwrap();
        }
        drop(alice);

        let mut alice = reopen(a_dir.path());
        let sent = |alice: &Client| {
            let pending = alice.snapshot().unwrap().pending_outbound;
            pending
                .into_iter()
                .filter(|item| item.kind == proto::OutboundKind::GroupMessage as i32)
                .collect::<Vec<_>>()
        };
        assert_eq!(sent(&alice).len(), 1);
        let item = sent(&alice)[0].item_id.clone();
        alice.group_item_delivered(&item).unwrap();
        drain(&mut alice);
        assert!(sent(&alice).is_empty(), "the relay has it");

        let again = alice.send_group_message(&group, &"once".into(), None, Some(ID));
        assert_eq!(again.unwrap(), id);
        assert!(sent(&alice).is_empty(), "nothing goes out twice");
    }
}

#[test]
fn a_retry_in_the_other_letter_case_sends_nothing_twice() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("bob").unwrap();
    let (id, edit) = (ID.to_ascii_lowercase(), EDIT.to_ascii_lowercase());
    for (id, edit) in [(id.as_str(), edit.as_str()), (ID, EDIT)] {
        alice
            .send_message(&to_bob, &"once".into(), None, Some(id))
            .unwrap();
        alice.edit_text(&to_bob, id, "edited", Some(edit)).unwrap();
    }
    let bodies = settle(&mut alice, &mut bob);
    assert_eq!(bodies.iter().filter_map(message).count(), 1);
    assert_eq!(
        bodies
            .iter()
            .filter(|body| matches!(body, EventBody::MessageEdited { .. }))
            .count(),
        1
    );
    for named in bodies.iter().filter_map(|body| match body {
        EventBody::Message { message_id, .. } | EventBody::Delivered { message_id, .. } => {
            Some(message_id)
        }
        _ => None,
    }) {
        assert_eq!(*named, id, "events name the id as the host first gave it");
    }

    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group, _) = create_group(&mut alice, &mut [&mut bob], &key);
    let group = hex::encode(group);
    let lower = alice.send_group_message(&group, &"once".into(), None, Some(&id));
    let upper = alice.send_group_message(&group, &"once".into(), None, Some(ID));
    assert_eq!(lower.unwrap(), upper.unwrap());
}

#[test]
fn an_id_that_is_not_a_uuid_is_refused_by_name() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("bob").unwrap();
    for id in [
        "",
        "1",
        "ack-event:6F9619FF-8B86-4D01-B42D-00CF4FC9",
        &"a".repeat(36),
    ] {
        let refused = alice.send_message(&to_bob, &"hi".into(), None, Some(id));
        assert!(
            matches!(&refused, Err(ClientError::InvalidMessageId(named)) if named == id),
            "{refused:?}"
        );
    }
}

#[test]
fn calls_about_someone_who_is_not_a_contact_name_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut alice = client(dir.path(), "Alice", "wss://a.relay.example/ws");
    for refused in [alice.mark_verified("00"), alice.rename("00", "Nobody")] {
        assert!(matches!(refused, Err(ClientError::UnknownContact(id)) if id == "00"));
    }
    let other = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::create(other.path(), "pw", TEST_COST).unwrap());
    let refused = Client::create(vault, "Bob", vec!["https://relay.example".into()]);
    assert!(matches!(refused, Err(ClientError::InvalidRelayUrl(_))));
}
