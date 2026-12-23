// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Removing, renaming, asking, and blocking people, and which of their relays
//! goes first.

use super::*;

const ONE: &str = "wss://one.relay.example/ws";
const TWO: &str = "wss://two.relay.example/ws";

fn chat(client: &Client, name: &str) -> Chat {
    let contact = client.resolve(name).unwrap();
    client.chats().unwrap()[&contact.member_id]
}

#[test]
fn a_removed_contact_is_gone_and_can_ask_again() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    alice.remove_contact(&to_bob).unwrap();
    assert!(alice.contacts().is_empty());
    assert!(!alice.is_blocked(&to_bob.member_id));
    assert!(matches!(
        alice.send_text(&to_bob, "hello?"),
        Err(ClientError::UnknownContact(_))
    ));
    assert!(alice.remove_contact(&to_bob).is_err());

    bob.remove_contact(&bob.resolve("Alice").unwrap()).unwrap();
    let to_alice = bob
        .add_contact(&card::share_link(&alice.card().unwrap()), false)
        .unwrap();
    bob.send_text(&to_alice, "it is me").unwrap();
    let bodies = settle(&mut bob, &mut alice);
    assert!(
        bodies
            .iter()
            .filter_map(message)
            .any(|m| m == ("Bob", "it is me", true))
    );
}

#[test]
fn a_scanned_contact_can_be_asked_first_and_stays_verified() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let to_bob = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    alice.make_request(&to_bob).unwrap();
    let asked = alice.resolve("Bob").unwrap();
    assert_eq!(asked.relationship, Relationship::OutgoingRequest);
    assert_eq!(asked.trust, TrustLevel::VerifiedInPerson);
    assert!(alice.make_request(&asked).is_err());
    assert_eq!(chat(&alice, "Bob"), Chat::default());

    alice.send_text(&asked, "we met at the pond").unwrap();
    assert!(chat(&alice, "Bob").introduction_sent);
    let bodies = settle(&mut alice, &mut bob);
    assert!(
        bodies
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "we met at the pond", true))
    );
    bob.accept_request(&bob.resolve("Alice").unwrap()).unwrap();
    settle(&mut bob, &mut alice);
    assert_eq!(
        alice.resolve("Bob").unwrap().relationship,
        Relationship::Contact
    );
    assert!(chat(&alice, "Bob").open);
}

#[test]
fn anyone_can_be_blocked_by_member_id_but_oneself() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_id = hex::encode(bob.member_id().as_bytes());
    alice.block_member(&bob_id, "Bob from the flock").unwrap();
    assert!(alice.is_blocked(&bob_id));
    assert_eq!(alice.blocked()[0].name, "Bob from the flock");

    let to_alice = bob
        .add_contact(&card::share_link(&alice.card().unwrap()), false)
        .unwrap();
    bob.send_text(&to_alice, "let me in").unwrap();
    assert!(deliver(&mut bob, &mut alice).is_empty());

    let own = hex::encode(alice.member_id().as_bytes());
    assert!(matches!(
        alice.block_member(&own, "me"),
        Err(ClientError::NotAllowed(_))
    ));
    assert!(matches!(
        alice.block_member("not an id", "x"),
        Err(ClientError::UnknownContact(_))
    ));
    assert_eq!(alice.blocked().len(), 1);
}

#[test]
fn a_new_name_is_on_the_next_card_and_survives_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut alice = client(dir.path(), "Alice", "wss://a.relay.example/ws");
    alice.set_name("Alice \u{202E}Dove").unwrap();
    assert_eq!(
        card::verify(&alice.card().unwrap()).unwrap().name,
        "Alice Dove"
    );
    drop(alice);
    assert_eq!(reopen(dir.path()).name(), "Alice Dove");
}

#[test]
fn a_preferred_relay_goes_first_until_the_contact_leaves_it() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", ONE);
    bob.set_relays(vec![ONE.into(), TWO.into()]).unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    let to_bob = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);

    assert!(
        alice
            .set_preferred_relay(&to_bob, Some("wss://other.example/ws"))
            .is_err()
    );
    alice.set_preferred_relay(&to_bob, Some(TWO)).unwrap();
    drop(alice);
    let mut alice = reopen(a_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    assert_eq!(to_bob.relays_in_order(), [TWO, ONE]);
    let places = |alice: &Client| -> Vec<(String, bool)> {
        let deposits = alice.pending_deposits().unwrap().into_iter();
        deposits
            .map(|deposit| (deposit.relay_url, deposit.fallback))
            .collect()
    };
    alice.send_text(&to_bob, "to your favourite").unwrap();
    assert_eq!(places(&alice), [(TWO.into(), false), (ONE.into(), true)]);
    settle(&mut alice, &mut bob);

    bob.set_relays(vec![ONE.into()]).unwrap();
    settle(&mut bob, &mut alice);
    let to_bob = alice.resolve("Bob").unwrap();
    assert_eq!(to_bob.preferred_relay, None);
    alice.send_text(&to_bob, "to the one you kept").unwrap();
    assert_eq!(places(&alice), [(ONE.into(), false)]);
}
