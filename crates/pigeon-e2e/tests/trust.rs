// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Directory-vouched contacts and trust levels over a real relay (ADR 0008).

use std::collections::HashMap;
use std::time::Duration;

use pigeon_client::directory::{Contact, TrustLevel};
use pigeon_client::event::EventBody;
use pigeon_e2e::scenario::{is_delivered, is_message};
use pigeon_e2e::{Peer, World};

const DIRECTORY: &str = "Example Accounts";

/// A host's key directory: account ids mapped to the cards their owners
/// published. Whoever runs it can map an account to any card.
#[derive(Default)]
struct FakeDirectory {
    cards: HashMap<&'static str, Vec<u8>>,
}

impl FakeDirectory {
    fn publish(&mut self, account: &'static str, owner: &Peer) {
        self.cards
            .insert(account, owner.client().card().expect("card"));
    }

    /// `host` looks `account` up and adds whoever the directory names.
    fn vouch(&self, host: &Peer, account: &str) -> Contact {
        host.vouch(&self.cards[account], DIRECTORY, account)
    }
}

fn vouched(account: &str) -> TrustLevel {
    TrustLevel::DirectoryVouched {
        directory: DIRECTORY.into(),
        account: account.into(),
    }
}

/// Alice and Bob find each other through the directory and exchange a
/// message each way.
fn chat_through_the_directory(world: &World) -> (FakeDirectory, Peer, Peer) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    let mut directory = FakeDirectory::default();
    directory.publish("alice", &alice);
    directory.publish("bob", &bob);
    directory.vouch(&alice, "bob");
    directory.vouch(&bob, "alice");
    alice.go_online();
    bob.go_online();

    alice.send("Bob", "found you");
    bob.expect("Alice's message, not a request", |b| {
        matches!(b, EventBody::Message { from, text, request: false, .. }
            if from.name == "Alice" && text == "found you")
    });
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    bob.send("Alice", "hi");
    alice.expect("Bob's reply", |b| is_message(b, "Bob", "hi"));
    (directory, alice, bob)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn vouched_contacts_chat_without_a_request_and_report_their_level() {
    let world = World::start();
    let (_directory, alice, bob) = chat_through_the_directory(&world);

    assert!(alice.requests().is_empty() && bob.requests().is_empty());
    assert_eq!(alice.contact("Bob").trust, vouched("bob"));
    assert_eq!(bob.contact("Alice").trust, vouched("alice"));
    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn comparing_safety_numbers_upgrades_a_vouched_contact_and_it_never_falls_back() {
    let world = World::start();
    let (directory, mut alice, mut bob) = chat_through_the_directory(&world);

    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
    let bob_id = alice.contact("Bob").member_id;
    alice
        .client()
        .mark_verified(&bob_id)
        .expect("mark verified");
    assert_eq!(alice.contact("Bob").trust, TrustLevel::VerifiedInPerson);
    assert_eq!(bob.contact("Alice").trust, vouched("alice"));

    let again = directory.vouch(&alice, "bob");
    assert_eq!(again.trust, TrustLevel::VerifiedInPerson);
    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
    alice.send("Bob", "still here");
    bob.expect("Alice's message", |b| is_message(b, "Alice", "still here"));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_remapped_account_is_a_separate_contact_and_a_loud_event() {
    let world = World::start();
    let (mut directory, mut alice, mut bob) = chat_through_the_directory(&world);
    let bob_before = alice.contact("Bob");
    alice
        .client()
        .mark_verified(&bob_before.member_id)
        .expect("mark verified");
    let mut mallory = world.peer("Mallory");
    mallory.go_online();

    directory.publish("bob", &mallory);
    let swapped = directory.vouch(&alice, "bob");
    alice.expect("the key change", |b| {
        matches!(b, EventBody::DirectoryKeyChanged { directory, account, previous, current }
            if directory == DIRECTORY && account == "bob"
                && previous.member_id == bob_before.member_id
                && current.member_id == swapped.member_id)
    });

    assert_ne!(swapped.member_id, bob_before.member_id);
    assert_eq!(swapped.trust, vouched("bob"));
    assert_eq!(alice.client().contacts().len(), 2);
    let bob_after = alice.contact("Bob");
    assert_eq!(bob_after.member_id, bob_before.member_id);
    assert_eq!(bob_after.trust, TrustLevel::VerifiedInPerson);

    alice.send("Bob", "the old chat");
    bob.expect("Alice's message in the old chat", |b| {
        is_message(b, "Alice", "the old chat")
    });
    assert!(!mallory.recorded().iter().any(
        |event| matches!(&event.body, EventBody::Message { text, .. } if text == "the old chat")
    ));
}

fn chat_both_ways(alice: &mut Peer, bob: &mut Peer) {
    alice.send("Bob", "found you");
    bob.expect("Alice's message, not a request", |b| {
        matches!(b, EventBody::Message { from, text, request: false, .. }
            if from.name == "Alice" && text == "found you")
    });
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    bob.send("Alice", "hi");
    alice.expect("Bob's reply", |b| is_message(b, "Bob", "hi"));
    assert!(alice.requests().is_empty() && bob.requests().is_empty());
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn vouching_works_when_the_other_persons_key_package_came_first() {
    for (first, second) in [("alice", "bob"), ("bob", "alice")] {
        let world = World::start();
        let mut alice = world.peer("Alice");
        let mut bob = world.peer("Bob");
        let mut directory = FakeDirectory::default();
        directory.publish("alice", &alice);
        directory.publish("bob", &bob);
        alice.go_online();
        bob.go_online();
        let (early, late) = if first == "alice" {
            (&alice, &bob)
        } else {
            (&bob, &alice)
        };
        directory.vouch(early, second);
        early.wait_until("the relay stores the KeyPackage", |client| {
            client.pending_deposits().expect("deposits").is_empty()
        });
        // Whoever reads the KeyPackage answers it with a Welcome.
        std::thread::sleep(Duration::from_secs(1));
        let added = directory.vouch(late, first);
        assert_eq!(added.trust, vouched(first));
        chat_both_ways(&mut alice, &mut bob);
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn two_people_who_vouch_for_each_other_at_once_can_chat() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    let mut directory = FakeDirectory::default();
    directory.publish("alice", &alice);
    directory.publish("bob", &bob);
    alice.go_online();
    bob.go_online();
    std::thread::scope(|scope| {
        scope.spawn(|| directory.vouch(&alice, "bob"));
        scope.spawn(|| directory.vouch(&bob, "alice"));
    });
    chat_both_ways(&mut alice, &mut bob);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn texts_sent_before_the_other_person_adds_the_sender_arrive_once_they_do() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    let mut directory = FakeDirectory::default();
    directory.publish("alice", &alice);
    directory.publish("bob", &bob);
    alice.go_online();
    bob.go_online();

    directory.vouch(&alice, "bob");
    let texts = ["are you there?", "it's Alice"];
    for text in texts {
        let id = alice.send("Bob", text);
        alice.expect(
            "the relay stores Alice's text",
            |b| matches!(b, EventBody::Sent { message_id } if *message_id == id),
        );
    }
    // Long enough for Bob's client to take both texts off the relay.
    std::thread::sleep(Duration::from_secs(1));
    let early = |bob: &mut Peer| {
        let recorded = bob.recorded().iter();
        recorded
            .filter_map(|event| match &event.body {
                EventBody::Message { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(early(&mut bob).is_empty(), "Bob has not added Alice yet");

    directory.vouch(&bob, "alice");
    bob.wait_until_recorded("Alice's early texts", |events| {
        let texts = events
            .iter()
            .filter(|event| matches!(event.body, EventBody::Message { .. }));
        texts.count() == 2
    });
    assert_eq!(early(&mut bob), texts);
    for _ in texts {
        alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    }
    chat_both_ways(&mut alice, &mut bob);
}
