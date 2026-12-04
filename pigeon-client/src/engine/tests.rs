// SPDX-License-Identifier: MPL-2.0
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

/// Delivers in both directions until neither side has anything left to send,
/// so KeyPackages, Welcomes, and the messages queued behind them all land.
fn settle(a: &mut Engine, b: &mut Engine) -> Vec<Notice> {
    let mut notices = Vec::new();
    for _ in 0..8 {
        if a.pending_deposits().unwrap().is_empty() && b.pending_deposits().unwrap().is_empty() {
            return notices;
        }
        notices.append(&mut deliver(a, b));
        notices.append(&mut deliver(b, a));
    }
    panic!("deliveries did not settle");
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
    let key_package = alice.pending_deposits().unwrap();
    assert_eq!(key_package.len(), 1, "registering sends one KeyPackage");
    assert_eq!(key_package[0].relay_url, "wss://b.relay.example/ws");

    alice.send_text(&bob_contact, "hi bob").unwrap();
    assert!(alice.send_text(&bob_contact, "again").is_err());
    assert_eq!(
        alice.pending_deposits().unwrap().len(),
        1,
        "the request waits for bob's Welcome"
    );

    assert!(deliver(&mut alice, &mut bob).is_empty());
    assert!(deliver(&mut bob, &mut alice).is_empty());
    let released = alice.pending_deposits().unwrap();
    assert!(!released.is_empty(), "the Welcome releases the request");
    assert!(released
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
    assert_eq!(
        alice_contact.member_id,
        hex::encode(alice.member_id().as_bytes())
    );
    assert!(bob.send_text(&alice_contact, "nope").is_err());

    bob.accept(&alice_contact).unwrap();
    let notices = settle(&mut bob, &mut alice);
    assert!(notices.contains(&Notice::Delivered { to: "Bob".into() }));
    assert!(notices.contains(&Notice::Accepted { by: "Bob".into() }));

    let alice_contact = bob.resolve("alice").unwrap();
    bob.send_text(&alice_contact, "welcome").unwrap();
    let notices = settle(&mut bob, &mut alice);
    assert!(notices.contains(&Notice::Message {
        from: "Bob".into(),
        text: "welcome".into()
    }));
    assert_eq!(
        alice.safety_number(&alice.resolve("bob").unwrap()).unwrap(),
        bob.safety_number(&alice_contact).unwrap()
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
    settle(&mut alice, &mut bob);

    alice.send_text(&bob_contact, "once").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    let frame = base64::engine::general_purpose::STANDARD
        .decode(&deposits[0].frame)
        .unwrap();
    assert_eq!(bob.receive(&frame).0, Disposition::Consumed);
    assert_eq!(bob.receive(&frame).0, Disposition::Consumed);
    let alice_id = hex::encode(alice.member_id().as_bytes());
    assert_eq!(bob.history(&alice_id).len(), 1);
    assert_eq!(bob.receive(b"garbage").0, Disposition::Consumed);
}

#[test]
fn an_olm_era_card_is_refused_with_a_request_for_a_new_one() {
    use pigeon_core::wire_proto;
    let dir = tempfile::tempdir().unwrap();
    let mut alice = engine(dir.path(), "Alice", "wss://a.relay.example/ws");
    let legacy = wire_proto::ContactCard {
        version: 3,
        ..Default::default()
    }
    .encode_to_vec();
    let error = alice
        .add_contact(&card::share_link(&legacy), false)
        .unwrap_err();
    assert!(error.to_string().contains("ask them to share a new card"));
    assert!(alice.contacts().is_empty());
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
    let pending = alice.pending_deposits().unwrap().len();
    drop(alice);

    assert!(Engine::open(Vault::open(a_dir.path(), "wrong").unwrap()).is_err());
    let alice = Engine::open(Vault::open(a_dir.path(), "pw").unwrap()).unwrap();
    assert_eq!(alice.public_identity(), identity);
    assert_eq!(alice.history(&bob_contact.member_id)[0].text, "persisted");
    assert_eq!(alice.pending_deposits().unwrap().len(), pending);
}

#[test]
fn a_message_shows_sent_only_after_the_relay_stores_it() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = engine(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_contact = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);

    let id = alice.send_text(&bob_contact, "queued").unwrap();
    let delivery = |alice: &Engine| {
        alice
            .history(&bob_contact.member_id)
            .iter()
            .find(|entry| entry.id == id)
            .unwrap()
            .delivery
    };
    assert_eq!(delivery(&alice), None, "a queued message is not sent");

    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    alice.deposit_confirmed(&deposits[0].item_id).unwrap();
    assert_eq!(delivery(&alice), Some(Delivery::Sent));
    drop(alice);
    let alice = Engine::open(Vault::open(a_dir.path(), "pw").unwrap()).unwrap();
    assert_eq!(
        delivery(&alice),
        Some(Delivery::Sent),
        "the receipt is sealed"
    );
}

#[test]
fn a_message_goes_to_every_relay_on_the_card_and_either_receipt_retires_it() {
    use base64::Engine as _;
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = engine(b_dir.path(), "Bob", "wss://one.relay.example/ws");
    bob.set_relays(vec![
        "wss://one.relay.example/ws".into(),
        "wss://two.relay.example/ws".into(),
    ])
    .unwrap();
    bob.add_contact(&card::share_link(&alice.card().unwrap()), true)
        .unwrap();
    let bob_contact = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);

    let id = alice.send_text(&bob_contact, "to both").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    let relays: Vec<_> = deposits.iter().map(|d| d.relay_url.as_str()).collect();
    assert_eq!(
        relays,
        ["wss://one.relay.example/ws", "wss://two.relay.example/ws"]
    );
    assert!(deposits.iter().all(|d| d.item_id == id));

    let mut notices = Vec::new();
    for deposit in &deposits {
        let frame = base64::engine::general_purpose::STANDARD
            .decode(&deposit.frame)
            .unwrap();
        let (disposition, mut received) = bob.receive(&frame);
        assert_eq!(
            disposition,
            Disposition::Consumed,
            "each relay's copy is acked"
        );
        notices.append(&mut received);
    }
    assert_eq!(
        notices,
        vec![Notice::Message {
            from: "Alice".into(),
            text: "to both".into()
        }]
    );

    alice.deposit_confirmed(&id).unwrap();
    assert!(alice.pending_deposits().unwrap().is_empty());
    alice.deposit_confirmed(&id).unwrap();
}

#[test]
fn a_newer_card_moves_delivery_to_its_relays_and_keeps_trust() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = engine(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = engine(b_dir.path(), "Bob", "wss://old.relay.example/ws");
    bob.add_contact(&card::share_link(&alice.card().unwrap()), true)
        .unwrap();
    let bob_contact = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);

    bob.set_relays(vec!["wss://new.relay.example/ws".into()])
        .unwrap();
    let refreshed = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    assert_eq!(
        refreshed.relays,
        vec!["wss://new.relay.example/ws".to_string()]
    );
    assert!(refreshed.verified);
    assert_eq!(refreshed.relationship, Relationship::Contact);
    assert_eq!(alice.contacts().len(), 1);

    alice.send_text(&bob_contact, "after the move").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    assert_eq!(deposits[0].relay_url, "wss://new.relay.example/ws");
}
