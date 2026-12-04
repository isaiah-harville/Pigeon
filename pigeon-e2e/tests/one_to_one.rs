// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! 1:1 scenarios over a real relay and a real post-quantum TLS proxy.

use pigeon_client::engine::{Delivery, Disposition, Notice, Relationship};
use pigeon_e2e::{take_envelope_without_ack, Peer, World};

/// Two peers who swapped cards in person, so their KeyPackages cross, both
/// online and past their first exchange.
fn paired(world: &World) -> (Peer, Peer) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.add(&bob.card(), true);
    bob.add(&alice.card(), true);
    alice.go_online();
    bob.go_online();
    alice.send("Bob", "first");
    bob.expect("Alice's first message", |n| is_message(n, "Alice", "first"));
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
    (alice, bob)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn peers_paired_by_card_message_both_ways_with_receipts_and_equal_safety_numbers() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.add(&bob.card(), true);
    bob.add(&alice.card(), true);
    alice.go_online();
    bob.go_online();

    let hello = alice.send("Bob", "hello bob");
    let first = bob.expect("Alice's message", |n| is_message(n, "Alice", "hello bob"));
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
    let hi = bob.send("Alice", "hello alice");
    let reply = alice.expect("Bob's reply", |n| is_message(n, "Bob", "hello alice"));
    bob.expect("Alice's receipt", |n| *n == delivered("Alice"));

    assert_eq!(delivery(&alice, "Bob", &hello), Some(Delivery::Delivered));
    assert_eq!(delivery(&bob, "Alice", &hi), Some(Delivery::Delivered));
    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
    assert!(alice.contact("Bob").verified && bob.contact("Alice").verified);
    eprintln!("latency: first message {first:?} (KeyPackage, Welcome, message), reply {reply:?}");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_request_is_accepted_and_then_both_sides_talk() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.add(&bob.card(), false);
    alice.go_online();
    bob.go_online();

    let request = alice.send("Bob", "hi, it's Alice");
    let arrived = bob.expect("Alice's request", |n| {
        *n == Notice::Request {
            from: "Alice".into(),
            text: "hi, it's Alice".into(),
        }
    });
    assert_eq!(
        bob.contact("Alice").relationship,
        Relationship::IncomingRequest
    );
    assert!(!bob.contact("Alice").verified);

    bob.accept("Alice");
    alice.expect("Bob's acceptance", |n| {
        *n == Notice::Accepted { by: "Bob".into() }
    });
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
    assert_eq!(alice.contact("Bob").relationship, Relationship::Contact);
    assert_eq!(delivery(&alice, "Bob", &request), Some(Delivery::Delivered));

    bob.send("Alice", "welcome");
    let reply = alice.expect("Bob's message", |n| is_message(n, "Bob", "welcome"));
    alice.send("Bob", "thanks");
    bob.expect("Alice's message, no longer a request", |n| {
        is_message(n, "Alice", "thanks")
    });
    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
    eprintln!("latency: request {arrived:?}, reply after accepting {reply:?}");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_frame_that_fails_to_apply_stays_on_the_relay_and_arrives_after_a_crash() {
    let world = World::start();
    let (mut alice, mut bob) = paired(&world);
    bob.crash();
    let id = alice.send("Bob", "survives a crash");
    alice.wait_until("the relay stored the message", |engine| {
        engine.pending_deposits().unwrap().is_empty()
    });
    assert_eq!(delivery(&alice, "Bob", &id), Some(Delivery::Sent));

    // A directory where the vault writes its next checkpoint makes every
    // save fail, the way a full disk would, even for root.
    bob.reopen();
    let blocker = bob.home().join("checkpoint.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let frame = take_envelope_without_ack(&bob, &world.relay_url(), world.tls.clone());
    let (disposition, notices) = bob.engine().receive(&frame);
    assert_eq!(disposition, Disposition::Retry);
    assert!(notices.is_empty());
    bob.crash();

    std::fs::remove_dir(&blocker).unwrap();
    bob.reopen();
    bob.go_online();
    bob.expect("the redelivered message", |n| {
        is_message(n, "Alice", "survives a crash")
    });
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
    let copies = bob
        .history("Alice")
        .iter()
        .filter(|entry| entry.text == "survives a crash")
        .count();
    assert_eq!(copies, 1);
}

fn is_message(notice: &Notice, from: &str, text: &str) -> bool {
    *notice
        == Notice::Message {
            from: from.into(),
            text: text.into(),
        }
}

fn delivered(to: &str) -> Notice {
    Notice::Delivered { to: to.into() }
}

fn delivery(peer: &Peer, with: &str, id: &str) -> Option<Delivery> {
    peer.history(with)
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.delivery)
}
