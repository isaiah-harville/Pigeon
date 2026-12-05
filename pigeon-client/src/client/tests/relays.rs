// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Relay changes: first contact over a card with several relays.

use pigeon_core::wire_proto;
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
    assert!(deposits
        .iter()
        .all(|d| d.recipient == bob.mailbox_address()));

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
