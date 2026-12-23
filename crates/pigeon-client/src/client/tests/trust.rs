// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::directory::TrustLevel;

const DIRECTORY: &str = "Example Accounts";

/// `host`'s key directory hands it `owner`'s card as the key for `account`.
fn vouch(host: &mut Client, owner: &Client, account: &str) -> Result<Contact, ClientError> {
    let attestation = Attestation::new(&owner.card().unwrap(), DIRECTORY, account)?;
    host.add_vouched_contact(&attestation)
}

fn vouched(account: &str) -> TrustLevel {
    TrustLevel::DirectoryVouched {
        directory: DIRECTORY.into(),
        account: account.into(),
    }
}

fn trust_of(client: &Client, name: &str) -> TrustLevel {
    client.resolve(name).unwrap().trust
}

fn same_safety_number(a: &Client, b: &Client) -> bool {
    let a_number = a.safety_number(&a.resolve(b.name()).unwrap()).unwrap();
    let b_number = b.safety_number(&b.resolve(a.name()).unwrap()).unwrap();
    a_number == b_number
}

#[test]
fn vouched_contacts_message_each_other_without_a_request() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");

    let bob_contact = vouch(&mut alice, &bob, "bob").unwrap();
    vouch(&mut bob, &alice, "alice").unwrap();
    assert_eq!(bob_contact.trust, vouched("bob"));
    assert_eq!(bob_contact.relationship, Relationship::Contact);
    assert_eq!(trust_of(&bob, "Alice"), vouched("alice"));

    alice.send_text(&bob_contact, "hello").unwrap();
    let bodies = settle(&mut alice, &mut bob);
    assert!(
        bodies
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "hello", false))
    );
    assert_eq!(alice.requests().count() + bob.requests().count(), 0);
    assert!(same_safety_number(&alice, &bob));
}

#[test]
fn only_a_compared_safety_number_makes_a_vouched_contact_verified_in_person() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    vouch(&mut alice, &bob, "bob").unwrap();
    vouch(&mut bob, &alice, "alice").unwrap();
    settle(&mut alice, &mut bob);
    assert!(same_safety_number(&alice, &bob));

    vouch(&mut alice, &bob, "bob").unwrap();
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    assert_eq!(trust_of(&alice, "Bob"), vouched("bob"));

    let member_id = alice.resolve("Bob").unwrap().member_id;
    alice.mark_verified(&member_id).unwrap();
    assert_eq!(trust_of(&alice, "Bob"), TrustLevel::VerifiedInPerson);
    assert!(same_safety_number(&alice, &bob));

    let revouched = vouch(&mut alice, &bob, "bob").unwrap();
    assert_eq!(revouched.trust, TrustLevel::VerifiedInPerson);
    drop(alice);
    assert_eq!(
        trust_of(&reopen(a_dir.path()), "Bob"),
        TrustLevel::VerifiedInPerson
    );
}

#[test]
fn a_remapped_account_adds_a_second_contact_and_a_key_change_event() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut alice = client(dirs[0].path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(dirs[1].path(), "Bob", "wss://b.relay.example/ws");
    let mallory = client(dirs[2].path(), "Mallory", "wss://m.relay.example/ws");
    let bob_contact = vouch(&mut alice, &bob, "bob").unwrap();
    alice.mark_verified(&bob_contact.member_id).unwrap();
    drain(&mut alice);

    let swapped = vouch(&mut alice, &mallory, "bob").unwrap();
    assert_ne!(swapped.member_id, bob_contact.member_id);
    assert_eq!(swapped.trust, vouched("bob"));
    assert_eq!(alice.contacts().len(), 2);
    assert_eq!(trust_of(&alice, "Bob"), TrustLevel::VerifiedInPerson);
    assert_eq!(
        alice.resolve("Bob").unwrap().member_id,
        bob_contact.member_id
    );

    drop(alice);
    let mut alice = reopen(dirs[0].path());
    let event = alice.next_event().unwrap().expect("the key change");
    assert!(event.id.starts_with("key-changed:"));
    assert_eq!(
        event.body,
        EventBody::DirectoryKeyChanged {
            directory: DIRECTORY.into(),
            account: "bob".into(),
            previous: crate::event::ContactRef {
                member_id: bob_contact.member_id.clone(),
                name: "Bob".into(),
                conversation_id: bob_contact.member_id.clone(),
            },
            current: crate::event::ContactRef {
                member_id: swapped.member_id.clone(),
                name: "Mallory".into(),
                conversation_id: swapped.member_id.clone(),
            },
        }
    );
    alice.ack(&event.id).unwrap();
    alice.ack(&event.id).unwrap();
    assert!(
        !drain(&mut alice)
            .iter()
            .any(|body| matches!(body, EventBody::DirectoryKeyChanged { .. }))
    );
    drop(alice);
    let mut alice = reopen(dirs[0].path());
    assert!(alice.next_event().unwrap().is_none());

    vouch(&mut alice, &mallory, "bob").unwrap();
    assert!(alice.next_event().unwrap().is_none(), "same key, no event");
}

#[test]
fn vouching_for_a_waiting_requester_accepts_their_request() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let alice_contact = bob
        .add_contact(&card::qr_payload(&alice.card().unwrap()), false)
        .unwrap();
    bob.send_text(&alice_contact, "hi").unwrap();
    settle(&mut alice, &mut bob);
    assert_eq!(alice.requests().count(), 1);

    let contact = vouch(&mut alice, &bob, "bob").unwrap();
    assert_eq!(contact.relationship, Relationship::Contact);
    assert_eq!(contact.trust, vouched("bob"));
    assert_eq!(alice.requests().count(), 0);
    let bodies = settle(&mut alice, &mut bob);
    assert!(
        bodies
            .iter()
            .any(|body| matches!(body, EventBody::Accepted { by, .. } if by.name == "Alice"))
    );
}

#[test]
fn a_directory_cannot_vouch_for_a_blocked_member() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let contact = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), false)
        .unwrap();
    alice.block(&contact).unwrap();

    let error = vouch(&mut alice, &bob, "bob").unwrap_err();
    assert!(error.to_string().contains("unblock them"), "{error}");
    assert_eq!(alice.blocked().len(), 1);
    assert!(alice.contacts().is_empty());
}

#[test]
fn an_attestation_must_name_a_printable_directory_and_account() {
    let dir = tempfile::tempdir().unwrap();
    let bob = client(dir.path(), "Bob", "wss://b.relay.example/ws");
    let card = bob.card().unwrap();
    for (directory, account) in [
        ("", "bob"),
        (DIRECTORY, ""),
        (DIRECTORY, " bob"),
        (DIRECTORY, "bob\u{202E}"),
        ("Example\nAccounts", "bob"),
        (DIRECTORY, &"b".repeat(257)),
    ] {
        let error = Attestation::new(&card, directory, account).unwrap_err();
        assert!(
            matches!(error, ClientError::InvalidAttestation { .. }),
            "{directory:?} {account:?}: {error}"
        );
    }
    assert!(Attestation::new(&card, DIRECTORY, &"b".repeat(256)).is_ok());
    assert!(matches!(
        Attestation::new(b"not a card", DIRECTORY, "bob"),
        Err(ClientError::Card(_))
    ));
}

#[test]
fn a_contact_sealed_before_trust_levels_keeps_its_verification() {
    let legacy = |verified: &str| {
        let json = format!(
            r#"{{"member_id":"00","name":"Bob","relays":[],"relationship":"Contact"{verified}}}"#
        );
        serde_json::from_str::<Contact>(&json).unwrap().trust
    };
    assert_eq!(legacy(r#","verified":true"#), TrustLevel::VerifiedInPerson);
    assert_eq!(legacy(r#","verified":false"#), TrustLevel::Unverified);
    assert_eq!(legacy(""), TrustLevel::Unverified);

    let contact = Contact {
        member_id: "00".into(),
        name: "Bob".into(),
        relays: Vec::new(),
        relationship: Relationship::Contact,
        trust: vouched("bob"),
        preferred_relay: None,
        account: None,
    };
    let round_trip: Contact =
        serde_json::from_slice(&serde_json::to_vec(&contact).unwrap()).unwrap();
    assert_eq!(round_trip, contact);
}

/// What Alice sends once she has added Bob and before he has added her, over a
/// restart of his client. `add` is how Bob then adds her.
fn writes_before_being_added(add: fn(&mut Client, &Client)) {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let bob_contact = vouch(&mut alice, &bob, "bob").unwrap();
    alice.send_text(&bob_contact, "one").unwrap();
    assert_eq!(settle(&mut alice, &mut bob), Vec::new());
    drop(bob);
    let mut bob = reopen(b_dir.path());
    alice.send_text(&bob_contact, "two").unwrap();
    let before = settle(&mut alice, &mut bob);
    assert_eq!(
        before,
        Vec::new(),
        "Bob sees nothing, and Alice gets no receipt"
    );
    assert_eq!(bob.requests().count(), 0);

    add(&mut bob, &alice);

    let received: Vec<_> = drain(&mut bob);
    let texts: Vec<_> = received.iter().filter_map(message).collect();
    assert_eq!(texts, [("Alice", "one", false), ("Alice", "two", false)]);
    let receipts = settle(&mut bob, &mut alice);
    let delivered = receipts
        .iter()
        .filter(|body| matches!(body, EventBody::Delivered { .. }))
        .count();
    assert_eq!(delivered, 2);
}

#[test]
fn messages_from_before_a_directory_vouched_for_the_sender_arrive() {
    writes_before_being_added(|bob, alice| {
        vouch(bob, alice, "alice").unwrap();
    });
}

#[test]
fn messages_from_before_the_senders_card_was_scanned_arrive() {
    writes_before_being_added(|bob, alice| {
        bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
            .unwrap();
    });
}
