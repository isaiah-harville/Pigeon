// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::vault::TEST_COST;

fn engine(dir: &std::path::Path, name: &str, relay: &str) -> Engine {
    let vault = Vault::create(dir, "pw", TEST_COST).unwrap();
    Engine::create(vault, name, vec![relay.into()]).unwrap()
}

/// Carries every pending deposit from `from` to `to`, as a relay would.
fn deliver(from: &mut Engine, to: &mut Engine) -> Vec<Notice> {
    use base64::Engine as _;
    let mut notices = Vec::new();
    for deposit in from.pending_deposits().unwrap() {
        assert_eq!(deposit.recipient, to.mailbox_address());
        let frame = base64::engine::general_purpose::STANDARD
            .decode(&deposit.frame)
            .unwrap();
        let (disposition, mut received) = to.receive(&frame);
        assert_eq!(disposition, Disposition::Consumed);
        notices.append(&mut received);
        from.deposit_confirmed(&deposit.item_id).unwrap();
    }
    notices
}

#[test]
fn request_accept_message_and_delivery_receipts_round_trip() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = engine(b_dir.path(), "Bob", "wss://b.relay.example/ws");

    let bob_card = card::share_link(&bob.card().unwrap());
    let bob_contact = alice.add_contact(&bob_card, false).unwrap();
    assert_eq!(
        bob_contact.relays,
        vec!["wss://b.relay.example/ws".to_string()]
    );
    alice.send_text(&bob_contact, "hi bob").unwrap();
    assert!(alice.send_text(&bob_contact, "again").is_err());
    assert!(alice
        .pending_deposits()
        .unwrap()
        .iter()
        .all(|deposit| deposit.relay_url == "wss://b.relay.example/ws"));

    let notices = deliver(&mut alice, &mut bob);
    assert_eq!(
        notices,
        vec![Notice::Request {
            from: "Alice".into(),
            text: "hi bob".into()
        }]
    );
    let alice_contact = bob.resolve("alice").unwrap();
    assert_eq!(alice_contact.relationship, Relationship::IncomingRequest);
    assert!(bob.send_text(&alice_contact, "nope").is_err());

    bob.accept(&alice_contact).unwrap();
    let notices = deliver(&mut bob, &mut alice);
    assert!(notices.contains(&Notice::Delivered { to: "Bob".into() }));
    assert!(notices.contains(&Notice::Accepted { by: "Bob".into() }));
    deliver(&mut alice, &mut bob);

    let alice_contact = bob.resolve("alice").unwrap();
    bob.send_text(&alice_contact, "welcome").unwrap();
    let notices = deliver(&mut bob, &mut alice);
    assert!(notices.contains(&Notice::Message {
        from: "Bob".into(),
        text: "welcome".into()
    }));
    assert_eq!(
        alice.safety_number(&alice.resolve("bob").unwrap()),
        bob.safety_number(&alice_contact)
    );
}

#[test]
fn redelivered_and_garbage_frames_are_consumed_without_duplicates() {
    use base64::Engine as _;
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = engine(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_contact = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    alice.send_text(&bob_contact, "once").unwrap();
    let deposit = alice.pending_deposits().unwrap().remove(0);
    let frame = base64::engine::general_purpose::STANDARD
        .decode(&deposit.frame)
        .unwrap();
    assert_eq!(bob.receive(&frame).0, Disposition::Consumed);
    assert_eq!(bob.receive(&frame).0, Disposition::Consumed);
    assert_eq!(bob.history(&hex::encode(alice.public_identity())).len(), 1);
    assert_eq!(bob.receive(b"garbage").0, Disposition::Consumed);
}

#[test]
fn state_survives_reopen_and_wrong_passphrase_is_refused() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = engine(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_contact = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    alice.send_text(&bob_contact, "persisted").unwrap();
    let identity = alice.public_identity();
    drop(alice);

    assert!(Engine::open(Vault::open(a_dir.path(), "wrong").unwrap()).is_err());
    let alice = Engine::open(Vault::open(a_dir.path(), "pw").unwrap()).unwrap();
    assert_eq!(alice.public_identity(), identity);
    assert_eq!(alice.history(&bob_contact.identity)[0].text, "persisted");
    assert_eq!(alice.pending_deposits().unwrap().len(), 1);
}
