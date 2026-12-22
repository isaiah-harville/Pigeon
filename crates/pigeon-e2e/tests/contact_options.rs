// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Preferring one of a contact's relays, asking someone scanned in person,
//! sending a message again, and removing a contact, over real relays.

use std::time::Duration;

use pigeon_client::client::{now_ms, Draft};
use pigeon_client::event::EventBody;
use pigeon_e2e::scenario::{copies, is_delivered, is_message, pair, wait_until_delivered};
use pigeon_e2e::{envelope_within, World};

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_preferred_relay_gets_messages_alone_and_holds_none_when_it_is_down() {
    let world = World::start();
    let mut first = world.another_relay("bobs-first-relay");
    let second = world.another_relay("bobs-second-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[second.url(), first.url()]);
    pair(&mut alice, &mut bob);
    let to = alice.contact("Bob");
    alice
        .client()
        .set_preferred_relay(&to, Some(&first.url()))
        .expect("prefer the first relay");

    // A copy already on its way to both relays must land before Bob leaves.
    alice.wait_until("nothing is left to send", |client| {
        client.pending_deposits().unwrap().is_empty()
    });
    bob.go_offline();
    let id = alice.send("Bob", "to the preferred relay");
    alice.expect(
        "the preferred relay stored it",
        |b| matches!(b, EventBody::Sent { message_id } if *message_id == id),
    );
    let quiet = Duration::from_secs(2);
    assert!(
        envelope_within(&bob, &second.url(), world.tls.clone(), quiet).is_none(),
        "the other relay is told nothing"
    );
    bob.go_online();
    bob.expect("the message", |b| {
        is_message(b, "Alice", "to the preferred relay")
    });

    first.relay.kill();
    let id = alice.send("Bob", "around the dead relay");
    bob.expect("the message through the other relay", |b| {
        is_message(b, "Alice", "around the dead relay")
    });
    wait_until_delivered(&mut alice, &id);
    assert_eq!(copies(&mut bob, "Alice", "around the dead relay"), 1);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn someone_scanned_in_person_can_be_asked_first() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.go_online();
    bob.go_online();
    let to = alice.add(&bob.card(), true);
    alice.client().make_request(&to).expect("ask first");
    alice.send("Bob", "we met at the pond");
    bob.expect(
        "a request",
        |b| matches!(b, EventBody::Message { text, request: true, .. } if text == "we met at the pond"),
    );
    bob.accept("Alice");
    alice.expect(
        "the acceptance",
        |b| matches!(b, EventBody::Accepted { by, .. } if by.name == "Bob"),
    );
    bob.send("Alice", "hello again");
    alice.expect("Bob's message", |b| is_message(b, "Bob", "hello again"));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_sent_again_is_one_message_and_a_removed_contact_can_ask_again() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let id = alice.send("Bob", "once");
    bob.expect("the message", |b| is_message(b, "Alice", "once"));
    wait_until_delivered(&mut alice, &id);
    let to = alice.contact("Bob");
    alice
        .client()
        .resend(&to, &id, &Draft::from("once"), None, now_ms())
        .expect("send it again");
    alice.kick();
    alice.expect("another receipt", |b| is_delivered(b, "Bob"));
    assert_eq!(copies(&mut bob, "Alice", "once"), 1);

    alice.client().remove_contact(&to).expect("remove Bob");
    assert!(alice.client().contacts().is_empty());
    let back = bob.contact("Alice");
    bob.client().remove_contact(&back).expect("remove Alice");
    bob.add(&alice.card(), false);
    bob.send("Alice", "it is me");
    alice.expect(
        "Bob's request",
        |b| matches!(b, EventBody::Message { text, request: true, .. } if text == "it is me"),
    );
}
