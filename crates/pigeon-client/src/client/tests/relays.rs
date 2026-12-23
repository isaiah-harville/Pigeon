// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Relay changes: first contact over a card with several relays.

use pigeon_core::wire_proto;
use pigeon_mesh::{MeshPacket, SessionEnvelope, envelope};
use prost::Message;

use super::*;

const ONE: &str = "wss://one.relay.example/ws";
const TWO: &str = "wss://two.relay.example/ws";

fn two_relay_client(dir: &Path, name: &str) -> Client {
    let mut client = client(dir, name, ONE);
    client.set_relays(vec![ONE.into(), TWO.into()]).unwrap();
    client
}

#[test]
fn a_first_keypackage_goes_to_every_relay_on_the_card() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = two_relay_client(b_dir.path(), "Bob");

    alice
        .add_contact(&card::share_link(&bob.card().unwrap()), false)
        .unwrap();
    let deposits = alice.pending_deposits().unwrap();
    let relays: Vec<_> = deposits.iter().map(|d| d.relay_url.as_str()).collect();
    assert_eq!(relays, [ONE, TWO]);
    assert!(
        deposits
            .iter()
            .all(|d| d.recipient == bob.mailbox_address())
    );

    assert_eq!(
        bob.receive(&decode(&deposits[1])).disposition(),
        Disposition::Consumed
    );
    drain(&mut bob);
    assert!(
        !bob.pending_deposits().unwrap().is_empty(),
        "the KeyPackage from the second relay alone opens the chat"
    );
}

#[test]
fn a_card_claiming_a_contacts_mailbox_does_not_redirect_their_messages() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, bob) = paired(a_dir.path(), b_dir.path());
    let forged = wire_proto::ContactCard {
        version: 4,
        name: "Mallory".into(),
        relay_urls: vec!["wss://mallory.relay.example/ws".into()],
        member_id: vec![7; 48],
        mailbox_address: bob.mailbox_address().to_vec(),
    }
    .encode_to_vec();
    alice
        .add_contact(&card::qr_payload(&forged), false)
        .unwrap();

    let bob_contact = alice.resolve("Bob").unwrap();
    alice.send_text(&bob_contact, "only to Bob").unwrap();
    let relays: Vec<_> = alice
        .pending_deposits()
        .unwrap()
        .into_iter()
        .map(|d| d.relay_url)
        .collect();
    assert!(!relays.is_empty());
    assert!(
        relays.iter().all(|url| url == "wss://b.relay.example/ws"),
        "{relays:?}"
    );
}

#[test]
fn a_second_relays_receipt_after_the_sent_event_was_acknowledged_is_ignored() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = two_relay_client(b_dir.path(), "Bob");
    alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::share_link(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    let contact = alice.resolve("Bob").unwrap();

    let id = alice.send_text(&contact, "to both").unwrap();
    alice.deposit_confirmed(&id);
    let sent = drain(&mut alice);
    assert!(sent.contains(&EventBody::Sent {
        message_id: id.clone()
    }));

    alice.deposit_confirmed(&id);
    assert_eq!(alice.next_event().unwrap(), None);
}

/// Registers Bob in Alice's core with a relay URL the core accepts but no
/// 1:1 transport serves, as a message request naming an `https://` relay
/// does.
fn register_with_unusable_relay(alice: &mut Client, bob: &Client) {
    alice
        .execute_proto(
            format!("register-unusable-relay:{}", new_uuid()),
            wire_proto::client_command::Body::RegisterPairwiseContact(
                wire_proto::RegisterPairwiseContact {
                    contact_card: bob.card().unwrap(),
                    relay_url: "https://b.relay.example/ws".into(),
                    relationship: wire_proto::PairwiseRelationship::Contact as i32,
                    own_relay_urls: alice.directory.relays.clone(),
                },
            ),
        )
        .unwrap();
}

fn relays_by_item(client: &Client) -> Vec<(String, String)> {
    client
        .pending_deposits()
        .unwrap()
        .into_iter()
        .map(|d| (d.item_id, d.relay_url))
        .collect()
}

#[test]
fn a_message_whose_core_relay_is_unusable_goes_to_the_card_relays() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    register_with_unusable_relay(&mut alice, &bob);

    let id = alice
        .send_text(&alice.resolve("Bob").unwrap(), "still arrives")
        .unwrap();
    assert_eq!(
        relays_by_item(&alice),
        [(id, "wss://b.relay.example/ws".to_owned())]
    );
    let deposit = &alice.pending_deposits().unwrap()[0];
    assert_eq!(
        bob.receive(&decode(deposit)).disposition(),
        Disposition::Consumed
    );
    assert!(
        drain(&mut bob)
            .iter()
            .any(|body| matches!(body, EventBody::Message { text, .. } if text == "still arrives"))
    );
}

#[test]
fn a_first_keypackage_whose_core_relay_is_unusable_goes_to_the_card_relays() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = two_relay_client(b_dir.path(), "Bob");
    register_with_unusable_relay(&mut alice, &bob);
    assert!(
        relays_by_item(&alice).is_empty(),
        "no card relays yet, and the core's relay is unusable"
    );

    alice
        .add_contact(&card::share_link(&bob.card().unwrap()), true)
        .unwrap();
    let relays: Vec<_> = relays_by_item(&alice)
        .into_iter()
        .map(|(_, url)| url)
        .collect();
    assert_eq!(relays, [ONE, TWO]);
}

#[test]
fn a_deposit_names_neither_its_sender_nor_its_core_item() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let contact = alice.resolve(bob.name()).unwrap();
    alice.send_text(&contact, "hi").unwrap();

    let deposits = alice.pending_deposits().unwrap();
    assert!(!deposits.is_empty());
    for deposit in &deposits {
        let packet = MeshPacket::decode(&decode(deposit)).unwrap();
        assert_eq!(packet.payload[2..34], envelope::ANONYMOUS_SENDER);
        let sealed = SessionEnvelope::decode(&packet.payload).unwrap();
        assert_eq!(
            deposit.request_id,
            crate::route::relay_request_id(&deposit.recipient, &sealed.payload)
        );
        assert_ne!(deposit.request_id, deposit.item_id);
        assert!(matches!(bob.receive(&decode(deposit)), Received::Applied));
    }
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
