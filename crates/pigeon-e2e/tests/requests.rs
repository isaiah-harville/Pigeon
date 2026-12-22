// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Message requests and blocking over a real relay.

use std::time::Duration;

use pigeon_client::event::{Event, EventBody};
use pigeon_e2e::scenario::{is_delivered, is_message};
use pigeon_e2e::{envelope_within, Peer, World};

/// Long enough for the relay to hand over anything it stores, which it does
/// as soon as the mailbox is authenticated.
const EMPTY_WITHIN: Duration = Duration::from_secs(2);

fn is_request(body: &EventBody, from: &str, text: &str) -> bool {
    matches!(body, EventBody::Message { from: sender, text: said, request: true, .. }
        if sender.name == from && said == text)
}

fn from_named(events: &[Event], name: &str) -> usize {
    events
        .iter()
        .filter(|event| match &event.body {
            EventBody::Message { from, .. } | EventBody::Activity { from, .. } => from.name == name,
            EventBody::Accepted { by, .. } => by.name == name,
            _ => false,
        })
        .count()
}

/// `from` adds Bob's card without meeting him and sends `text` as a request.
fn request_bob(from: &mut Peer, bob: &Peer, text: &str) {
    request(from, bob, "Bob", text);
}

/// `from` adds `to`'s card, which names them `to_name`, and sends `text` as
/// a request.
fn request(from: &mut Peer, to: &Peer, to_name: &str, text: &str) {
    from.add(&to.card(), false);
    from.send(to_name, text);
}

/// Asserts the relay holds nothing more for `peer`, who must be offline.
fn assert_mailbox_empty(world: &World, peer: &Peer) {
    let left = envelope_within(peer, &world.relay_url(), world.tls.clone(), EMPTY_WITHIN);
    assert!(
        left.is_none(),
        "the relay still holds a frame for the mailbox"
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_declined_request_is_forgotten_and_leaves_nothing_on_the_relay() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.go_online();
    bob.go_online();

    request_bob(&mut alice, &bob, "hi, it's Alice");
    bob.expect("Alice's request", |b| {
        is_request(b, "Alice", "hi, it's Alice")
    });
    assert_eq!(bob.requests(), ["Alice"]);

    bob.decline("Alice");
    assert!(bob.requests().is_empty());
    assert!(bob.client().resolve("Alice").is_err());
    assert!(bob.client().blocked().is_empty());
    bob.go_offline();
    assert_mailbox_empty(&world, &bob);
}

/// Mirrors the app's `testBlockedIdentityCannotReopenAChatOrStallOtherDelivery`.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_blocked_sender_cannot_reach_bob_again_and_others_still_get_through() {
    let world = World::start();
    let mut mallory = world.peer("Mallory");
    let mut bob = world.peer("Bob");
    let mut carol = world.peer("Carol");
    mallory.go_online();
    bob.go_online();
    carol.go_online();

    request_bob(&mut mallory, &bob, "hello");
    bob.expect("Mallory's request", |b| is_request(b, "Mallory", "hello"));
    bob.block("Mallory");
    let before = from_named(bob.recorded(), "Mallory");

    // Mallory starts over: her fresh KeyPackage reaches Bob's mailbox.
    mallory.block("Bob");
    request_bob(&mut mallory, &bob, "after the block");
    mallory.wait_until("the relay stored the fresh KeyPackage", |client| {
        client
            .pending_deposits()
            .is_ok_and(|deposits| deposits.is_empty())
    });

    request_bob(&mut carol, &bob, "hi from Carol");
    bob.expect("Carol's request, behind Mallory's", |b| {
        is_request(b, "Carol", "hi from Carol")
    });
    assert_eq!(from_named(bob.recorded(), "Mallory"), before);
    assert_eq!(bob.requests(), ["Carol"]);
    assert!(bob.client().resolve("Mallory").is_err());

    bob.go_offline();
    assert_mailbox_empty(&world, &bob);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn bob_unblocks_mallory_by_adding_her_card_and_they_chat() {
    let world = World::start();
    let mut mallory = world.peer("Mallory");
    let mut bob = world.peer("Bob");
    mallory.go_online();
    bob.go_online();

    request_bob(&mut mallory, &bob, "hello");
    bob.expect("Mallory's request", |b| is_request(b, "Mallory", "hello"));
    bob.block("Mallory");
    assert_eq!(bob.client().blocked()[0].name, "Mallory");

    bob.add(&mallory.card(), true);
    assert!(bob.client().blocked().is_empty());
    bob.send("Mallory", "you are back");
    mallory.expect("Bob's message", |b| is_message(b, "Bob", "you are back"));
    bob.expect("Mallory's receipt", |b| is_delivered(b, "Mallory"));
    mallory.send("Bob", "thanks");
    bob.expect("Mallory's reply", |b| is_message(b, "Mallory", "thanks"));
    mallory.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    assert_eq!(mallory.safety_number("Bob"), bob.safety_number("Mallory"));
}

/// The blocked member asks again while blocked, so her fresh KeyPackage is
/// dropped. The blocking member then unblocks her by adding her card. The
/// chat must open whichever of them has the lower member id.
fn unblock_after_a_dropped_request(blocked_id_is_higher: bool) {
    let world = World::start();
    let ann = world.peer("Ann");
    let ben = world.peer("Ben");
    let ann_is_lower = ann.member_id() < ben.member_id();
    let ((mut bob, bob_name), (mut mallory, mallory_name)) = if ann_is_lower == blocked_id_is_higher
    {
        ((ann, "Ann"), (ben, "Ben"))
    } else {
        ((ben, "Ben"), (ann, "Ann"))
    };
    assert_eq!(mallory.member_id() > bob.member_id(), blocked_id_is_higher);
    let mut carol = world.peer("Carol");
    mallory.go_online();
    bob.go_online();
    carol.go_online();

    request(&mut mallory, &bob, bob_name, "hello");
    bob.expect("the first request", |b| {
        is_request(b, mallory_name, "hello")
    });
    bob.block(mallory_name);
    mallory.block(bob_name);
    request(&mut mallory, &bob, bob_name, "after the block");
    mallory.wait_until("the relay stored the fresh KeyPackage", |client| {
        client
            .pending_deposits()
            .is_ok_and(|deposits| deposits.is_empty())
    });
    request(&mut carol, &bob, bob_name, "hi from Carol");
    bob.expect("Carol's request, behind the dropped KeyPackage", |b| {
        is_request(b, "Carol", "hi from Carol")
    });

    bob.add(&mallory.card(), true);
    assert!(bob.client().blocked().is_empty());
    bob.expect("the request sent while blocked", |b| {
        is_message(b, mallory_name, "after the block")
    });
    bob.send(mallory_name, "you are back");
    mallory.expect("the unblocking message", |b| {
        is_message(b, bob_name, "you are back")
    });
    mallory.send(bob_name, "thanks");
    bob.expect("the reply", |b| is_message(b, mallory_name, "thanks"));
    mallory.expect("the receipt", |b| is_delivered(b, bob_name));
    assert_eq!(
        mallory.safety_number(bob_name),
        bob.safety_number(mallory_name)
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn unblocking_by_card_after_a_dropped_request_opens_the_chat_when_the_blocked_id_is_higher() {
    unblock_after_a_dropped_request(true);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn unblocking_by_card_after_a_dropped_request_opens_the_chat_when_the_blocked_id_is_lower() {
    unblock_after_a_dropped_request(false);
}
