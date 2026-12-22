// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;

use base64::Engine as _;

use super::*;
use crate::event::EventBody;
use crate::vault::{STORES, TEST_COST};

mod acks;
mod attachments;
mod changes;
mod contact_steps;
pub(crate) mod coordinator;
mod groups;
mod invites;
mod link_previews;
mod moves;
mod partial_vaults;
mod relays;
mod repeats;
mod requests;
mod spool;
mod trust;
mod welcome;

fn client(dir: &Path, name: &str, relay: &str) -> Client {
    let vault = Vault::create(dir, "pw", TEST_COST).unwrap();
    Client::create(Arc::new(vault), name, vec![relay.into()]).unwrap()
}

fn reopen(dir: &Path) -> Client {
    Client::open(Arc::new(Vault::open(dir, "pw").unwrap())).unwrap()
}

fn decode(deposit: &Deposit) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(&deposit.frame)
        .unwrap()
}

/// A host that keeps every event it is handed and acknowledges it.
pub(crate) fn drain(client: &mut Client) -> Vec<EventBody> {
    let mut bodies = Vec::new();
    while let Some(event) = client.next_event().unwrap() {
        client.ack(&event.id).unwrap();
        bodies.push(event.body);
    }
    bodies
}

/// Carries every pending deposit from `from` to `to`, as a relay would, and
/// lets both hosts drain their events.
fn deliver(from: &mut Client, to: &mut Client) -> Vec<EventBody> {
    for deposit in from.pending_deposits().unwrap() {
        assert_eq!(deposit.recipient, to.mailbox_address());
        assert_eq!(
            to.receive(&decode(&deposit)).disposition(),
            Disposition::Consumed
        );
        from.deposit_confirmed(&deposit.item_id);
    }
    drain(from);
    drain(to)
}

/// Delivers in both directions until neither side has anything left to send,
/// so KeyPackages, Welcomes, and the messages queued behind them all land.
fn settle(a: &mut Client, b: &mut Client) -> Vec<EventBody> {
    let mut bodies = Vec::new();
    for _ in 0..8 {
        if a.pending_deposits().unwrap().is_empty() && b.pending_deposits().unwrap().is_empty() {
            return bodies;
        }
        bodies.append(&mut deliver(a, b));
        bodies.append(&mut deliver(b, a));
    }
    panic!("deliveries did not settle");
}

/// Alice and Bob swapped cards in person and finished their first exchange.
pub(crate) fn paired(a_dir: &Path, b_dir: &Path) -> (Client, Client) {
    let mut alice = client(a_dir, "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir, "Bob", "wss://b.relay.example/ws");
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    (alice, bob)
}

/// Queues a text from `from` to `to` and applies it on `to` without letting
/// either host drain. Returns the message id.
fn send_unread(from: &mut Client, to: &mut Client, text: &str) -> String {
    let contact = from.resolve(to.name()).unwrap();
    let id = from.send_text(&contact, text).unwrap();
    let deposits = from.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    assert_eq!(
        to.receive(&decode(&deposits[0])).disposition(),
        Disposition::Consumed
    );
    id
}

impl Client {
    /// Pretends every contact acknowledged the last card this user sent.
    pub(crate) fn forget_moves(&mut self) {
        for dropped in &mut self.directory.dropped {
            dropped.awaiting.clear();
        }
        self.save().unwrap();
    }

    pub(crate) fn set_contact_relays(&mut self, contact: &Contact) {
        self.directory
            .find_mut(&contact.member_id)
            .unwrap()
            .relays
            .clone_from(&contact.relays);
    }
}

fn message(body: &EventBody) -> Option<(&str, &str, bool)> {
    match body {
        EventBody::Message {
            from,
            text,
            request,
            ..
        } => Some((from.name.as_str(), text.as_str(), *request)),
        _ => None,
    }
}

fn delivered_to(bodies: &[EventBody], name: &str) -> bool {
    bodies
        .iter()
        .any(|body| matches!(body, EventBody::Delivered { to, .. } if to.name == name))
}

#[test]
fn request_accept_message_and_delivery_receipts_round_trip() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");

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

    let bodies = deliver(&mut alice, &mut bob);
    let messages: Vec<_> = bodies.iter().filter_map(message).collect();
    assert_eq!(messages, vec![("Alice", "hi bob", true)]);
    let alice_contact = bob.resolve("alice").unwrap();
    assert_eq!(alice_contact.relationship, Relationship::IncomingRequest);
    assert_eq!(
        alice_contact.member_id,
        hex::encode(alice.member_id().as_bytes())
    );
    assert!(bob.send_text(&alice_contact, "nope").is_err());

    bob.accept_request(&alice_contact).unwrap();
    let bodies = settle(&mut bob, &mut alice);
    assert!(delivered_to(&bodies, "Bob"));
    assert!(bodies
        .iter()
        .any(|body| matches!(body, EventBody::Accepted { by, .. } if by.name == "Bob")));
    assert_eq!(
        alice.resolve("bob").unwrap().relationship,
        Relationship::Contact
    );

    let alice_contact = bob.resolve("alice").unwrap();
    bob.send_text(&alice_contact, "welcome").unwrap();
    let bodies = settle(&mut bob, &mut alice);
    assert!(bodies
        .iter()
        .filter_map(message)
        .any(|m| m == ("Bob", "welcome", false)));
    assert_eq!(
        alice.safety_number(&alice.resolve("bob").unwrap()).unwrap(),
        bob.safety_number(&alice_contact).unwrap()
    );
}

#[test]
fn redelivered_and_garbage_frames_are_consumed_without_a_second_event() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let bob_contact = alice.resolve("bob").unwrap();

    alice.send_text(&bob_contact, "once").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    let frame = decode(&deposits[0]);
    assert_eq!(bob.receive(&frame).disposition(), Disposition::Consumed);
    assert_eq!(bob.receive(&frame).disposition(), Disposition::Consumed);
    assert_eq!(drain(&mut bob).len(), 1);
    assert_eq!(bob.receive(b"garbage").disposition(), Disposition::Consumed);
    assert!(bob.next_event().unwrap().is_none());
}

#[test]
fn an_unacknowledged_event_is_redelivered_after_reopen_with_the_same_id() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "keep me");

    let first = bob.next_event().unwrap().expect("an event");
    assert_eq!(message(&first.body), Some(("Alice", "keep me", false)));
    assert_eq!(bob.next_event().unwrap(), Some(first.clone()), "peek again");
    drop(bob);

    let mut bob = reopen(b_dir.path());
    assert_eq!(bob.next_event().unwrap(), Some(first.clone()));
    bob.ack(&first.id).unwrap();
    assert!(bob.next_event().unwrap().is_none());
}

#[test]
fn an_acknowledged_event_is_never_redelivered() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "once only");

    let event = bob.next_event().unwrap().unwrap();
    bob.ack(&event.id).unwrap();
    assert!(bob.next_event().unwrap().is_none());
    drop(bob);
    let mut bob = reopen(b_dir.path());
    assert!(bob.next_event().unwrap().is_none());
}

#[test]
fn a_duplicate_ack_is_a_no_op_and_an_unknown_id_is_an_error_naming_it() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "ack twice");

    let event = bob.next_event().unwrap().unwrap();
    bob.ack(&event.id).unwrap();
    let receipts = bob.pending_deposits().unwrap().len();
    bob.ack(&event.id).unwrap();
    assert_eq!(
        bob.pending_deposits().unwrap().len(),
        receipts,
        "no second receipt"
    );

    let error = bob.ack("no-such-event").unwrap_err();
    assert!(matches!(error, ClientError::UnknownEvent(_)));
    assert!(error.to_string().contains("\"no-such-event\""));
}

#[test]
fn the_delivery_receipt_waits_for_the_host_ack() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let id = send_unread(&mut alice, &mut bob, "receipt after ack");

    let event = bob.next_event().unwrap().unwrap();
    assert!(
        bob.pending_deposits().unwrap().is_empty(),
        "no receipt before the host acknowledges"
    );
    bob.ack(&event.id).unwrap();
    assert_eq!(bob.pending_deposits().unwrap().len(), 1);
    let bodies = deliver(&mut bob, &mut alice);
    assert!(bodies
        .iter()
        .any(|body| matches!(body, EventBody::Delivered { message_id, .. } if *message_id == id)));
}

#[test]
fn a_message_is_sent_once_the_relay_stores_it_and_the_host_acknowledges() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let bob_contact = alice.resolve("bob").unwrap();

    let id = alice.send_text(&bob_contact, "queued").unwrap();
    assert!(alice.next_event().unwrap().is_none(), "queued is not sent");
    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);

    alice.deposit_confirmed(&deposits[0].item_id);
    assert!(
        alice.pending_deposits().unwrap().is_empty(),
        "a stored item is not deposited again"
    );
    let sent = alice.next_event().unwrap().unwrap();
    assert_eq!(sent.body, EventBody::Sent { message_id: id });
    drop(alice);

    let mut alice = reopen(a_dir.path());
    assert_eq!(
        alice.pending_deposits().unwrap().len(),
        1,
        "a crash before the host ack deposits it again"
    );
    alice.deposit_confirmed(&deposits[0].item_id);
    let sent = alice.next_event().unwrap().unwrap();
    alice.ack(&sent.id).unwrap();
    drop(alice);
    let mut alice = reopen(a_dir.path());
    assert!(alice.pending_deposits().unwrap().is_empty());
    assert!(alice.next_event().unwrap().is_none());
}

#[test]
fn receiving_a_message_takes_at_most_one_sealed_write_more_than_before() {
    // Trunk's engine made 4 sealed writes per received message: the core
    // apply, the app state with history, the receipt, and the event ack.
    const BASELINE: usize = 4;
    const HOST_HISTORY_WRITE: usize = 1;
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let bob_contact = alice.resolve("bob").unwrap();
    alice.send_text(&bob_contact, "count").unwrap();
    let frame = decode(&alice.pending_deposits().unwrap()[0]);

    let before = STORES.with(|count| count.get());
    assert_eq!(bob.receive(&frame).disposition(), Disposition::Consumed);
    assert_eq!(drain(&mut bob).len(), 1);
    let writes = STORES.with(|count| count.get()) - before + HOST_HISTORY_WRITE;
    eprintln!("sealed writes per received message: {writes} (baseline {BASELINE})");
    assert!(writes <= BASELINE + 1, "{writes} sealed writes");
}

#[test]
fn an_olm_era_card_is_refused_with_a_request_for_a_new_one() {
    use pigeon_core::wire_proto;
    let dir = tempfile::tempdir().unwrap();
    let mut alice = client(dir.path(), "Alice", "wss://a.relay.example/ws");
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
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_contact = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    alice.send_text(&bob_contact, "persisted").unwrap();
    let identity = alice.public_identity();
    let pending = alice.pending_deposits().unwrap().len();
    drop(alice);

    assert!(Client::open(Arc::new(Vault::open(a_dir.path(), "wrong").unwrap())).is_err());
    let alice = reopen(a_dir.path());
    assert_eq!(alice.public_identity(), identity);
    assert_eq!(alice.contacts(), [bob_contact]);
    assert_eq!(alice.pending_deposits().unwrap().len(), pending);
}

#[test]
fn a_directory_sealed_under_the_legacy_label_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
    drop(
        Client::create(
            vault.clone(),
            "Ada",
            vec!["wss://a.relay.example/ws".into()],
        )
        .unwrap(),
    );
    let directory = vault.load("directory").unwrap().unwrap();
    let mut legacy: serde_json::Value = serde_json::from_slice(&directory).unwrap();
    legacy["history"] = serde_json::json!({});
    vault
        .store("app", &serde_json::to_vec(&legacy).unwrap())
        .unwrap();
    std::fs::remove_file(dir.path().join("directory.sealed")).unwrap();

    let ada = Client::open(vault).unwrap();
    assert_eq!(ada.name(), "Ada");
    assert_eq!(ada.relays(), ["wss://a.relay.example/ws"]);
}

#[test]
fn a_message_goes_to_every_relay_on_the_card_and_either_receipt_retires_it() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://one.relay.example/ws");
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

    for deposit in &deposits {
        assert_eq!(
            bob.receive(&decode(deposit)).disposition(),
            Disposition::Consumed,
            "each relay's copy is acked"
        );
    }
    let bodies = drain(&mut bob);
    let messages: Vec<_> = bodies.iter().filter_map(message).collect();
    assert_eq!(messages, [("Alice", "to both", false)]);

    alice.deposit_confirmed(&id);
    assert!(alice.pending_deposits().unwrap().is_empty());
    alice.deposit_confirmed(&id);
    let sent = drain(&mut alice)
        .iter()
        .filter(|body| matches!(body, EventBody::Sent { message_id } if *message_id == id))
        .count();
    assert_eq!(sent, 1, "two relay receipts make one Sent event");
}

#[test]
fn a_newer_card_moves_delivery_to_its_relays_and_keeps_trust() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://old.relay.example/ws");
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
    assert_eq!(refreshed.trust, TrustLevel::VerifiedInPerson);
    assert_eq!(refreshed.relationship, Relationship::Contact);
    assert_eq!(alice.contacts().len(), 1);

    alice.send_text(&bob_contact, "after the move").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    assert_eq!(deposits[0].relay_url, "wss://new.relay.example/ws");
}
