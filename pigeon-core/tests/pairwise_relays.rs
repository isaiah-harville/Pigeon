// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Where 1:1 chat objects are delivered: the hints a KeyPackage carries, the
//! mailbox a contact's card names, and the card update a contact sends in
//! the chat when its relays change.

mod common;

use common::chat::*;
use common::decode_outbound;
use pigeon_core::{ClientCommand, ClientOutput, ContactCard, Error, wire_proto};
use prost::Message;

const MINE: [&str; 2] = ["wss://mine-one.example/ws", "wss://mine-two.example/ws"];

fn register_with_own_relays(
    client: &mut Client,
    id: &str,
    card: Vec<u8>,
    own: &[&str],
) -> Result<ClientOutput, Error> {
    let command = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: id.into(),
        body: Some(wire_proto::client_command::Body::RegisterPairwiseContact(
            wire_proto::RegisterPairwiseContact {
                contact_card: card,
                relay_url: RELAY.into(),
                relationship: wire_proto::PairwiseRelationship::OutgoingRequest as i32,
                own_relay_urls: own.iter().map(|url| url.to_string()).collect(),
            },
        )),
    };
    client.execute(ClientCommand::decode(&command.encode_to_vec())?)
}

fn key_package_hints(bytes: &[u8]) -> Vec<String> {
    match envelope(bytes).body {
        Some(wire_proto::pairwise_envelope::Body::KeyPackage(key_package)) => {
            key_package.relay_urls
        }
        _ => panic!("not a KeyPackage"),
    }
}

#[test]
fn a_key_package_names_the_senders_own_relays_and_the_welcome_follows_them() {
    let mut alice = client(1);
    let mut bob = client(2);
    let added = register_with_own_relays(&mut alice, "add-bob", card(&bob, "Bob"), &MINE).unwrap();
    let key_package = envelopes(&added);
    assert_eq!(key_package_hints(&key_package[0]), MINE);

    let answered = apply(&mut bob, "bob-in", &key_package[0]).unwrap();
    let welcome: Vec<_> = answered.outbound.iter().map(decode_outbound).collect();
    assert_eq!(welcome.len(), 1);
    assert!(is_welcome(&welcome[0].payload));
    assert_eq!(welcome[0].relay_url, MINE[0]);
}

#[test]
fn without_own_relays_a_key_package_names_the_contacts_relay() {
    let mut alice = client(1);
    let bob = client(2);
    let added = register_with_own_relays(&mut alice, "add-bob", card(&bob, "Bob"), &[]).unwrap();
    assert_eq!(key_package_hints(&envelopes(&added)[0]), [RELAY]);
}

#[test]
fn own_relays_that_are_not_relay_urls_are_refused() {
    let mut alice = client(1);
    let bob = client(2);
    for own in [&["mailto:someone@example.com"][..], &["wss://a/ws"; 9][..]] {
        assert!(register_with_own_relays(&mut alice, "add-bob", card(&bob, "Bob"), own).is_err());
    }
}

#[test]
fn before_the_chat_opens_the_snapshot_names_the_cards_mailbox() {
    let mut alice = client(1);
    let bob = client(2);
    let bob_card = card(&bob, "Bob");
    register_with_own_relays(&mut alice, "add-bob", bob_card.clone(), &MINE).unwrap();
    let state = contact(&alice, member(2));
    assert!(state.identity.is_empty());
    assert_eq!(
        state.mailbox_address,
        ContactCard::decode(&bob_card).unwrap().mailbox_address()
    );
}

fn card_update(id: &str, to: u8, card: Vec<u8>) -> ClientCommand {
    ClientCommand::send_direct_contact_card_update(id, member(to), card, 5).unwrap()
}

#[test]
fn a_card_update_reaches_the_contact_in_the_chat() {
    let (mut alice, mut bob) = chatting();
    let moved = alice
        .contact_card("Alice", vec!["wss://new.relay.example/ws".into()])
        .unwrap();
    let sent = alice
        .execute(card_update("move", 2, moved.clone()))
        .unwrap();
    let applied = apply(&mut bob, "bob-in", &envelopes(&sent)[0]).unwrap();
    let event = wire_proto::AppEvent::decode(applied.events[0].encode().as_slice()).unwrap();
    let Some(wire_proto::app_event::Body::DirectApplicationReceived(received)) = event.body else {
        panic!("not a direct application");
    };
    let Some(wire_proto::direct_application::Body::ContactCardUpdate(update)) =
        received.application.unwrap().body
    else {
        panic!("not a card update");
    };
    assert_eq!(update.contact_card, moved);
    assert_eq!(received.sender_member_id, member(1).as_bytes());
}

#[test]
fn a_client_sends_only_its_own_card_and_only_to_a_contact() {
    let (mut alice, bob) = chatting();
    let bobs_card = card(&bob, "Bob");
    assert!(matches!(
        alice.execute(card_update("forged", 2, bobs_card)),
        Err(Error::InvalidSignature)
    ));

    let mut carol_side = client(1);
    let dave = client(4);
    register(
        &mut carol_side,
        "request",
        card(&dave, "Dave"),
        wire_proto::PairwiseRelationship::OutgoingRequest,
    );
    let own = card(&carol_side, "Alice");
    assert!(matches!(
        carol_side.execute(card_update("to-a-request", 4, own)),
        Err(Error::InvalidSignature)
    ));
}

#[test]
fn a_card_update_that_is_not_a_card_is_refused() {
    for bytes in [Vec::new(), vec![0xff; 16], vec![0; 4096]] {
        assert!(
            ClientCommand::send_direct_contact_card_update("bad", member(2), bytes, 5).is_err()
        );
    }
}
