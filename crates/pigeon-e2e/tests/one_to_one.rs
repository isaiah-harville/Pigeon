// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! 1:1 scenarios over a real relay and a real post-quantum TLS proxy.

use std::time::{Duration, Instant};

use pigeon_client::change::{self, MessageChange, MessageChangeRefusal, Original, EDIT_WINDOW_MS};
use pigeon_client::client::{now_ms, Disposition};
use pigeon_client::directory::{Relationship, TrustLevel};
use pigeon_client::event::EventBody;
use pigeon_e2e::scenario::{
    copies, delivery, is_delivered, is_message, pair, wait_until_delivered, Delivery,
};
use pigeon_e2e::{take_envelope_without_ack, Peer, World, DEADLINE};

fn paired(world: &World) -> (Peer, Peer) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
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
    let first = bob.expect("Alice's message", |b| is_message(b, "Alice", "hello bob"));
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    let hi = bob.send("Alice", "hello alice");
    let reply = alice.expect("Bob's reply", |b| is_message(b, "Bob", "hello alice"));
    bob.expect("Alice's receipt", |b| is_delivered(b, "Alice"));

    assert_eq!(delivery(&mut alice, &hello), Some(Delivery::Delivered));
    assert_eq!(delivery(&mut bob, &hi), Some(Delivery::Delivered));
    assert_eq!(alice.safety_number("Bob"), bob.safety_number("Alice"));
    assert!(
        alice.contact("Bob").trust == TrustLevel::VerifiedInPerson
            && bob.contact("Alice").trust == TrustLevel::VerifiedInPerson
    );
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
    let arrived = bob.expect("Alice's request", |b| {
        matches!(b, EventBody::Message { from, text, request: true, .. }
            if from.name == "Alice" && text == "hi, it's Alice")
    });
    assert_eq!(
        bob.contact("Alice").relationship,
        Relationship::IncomingRequest
    );
    assert_eq!(bob.contact("Alice").trust, TrustLevel::Unverified);

    bob.accept("Alice");
    alice.expect(
        "Bob's acceptance",
        |b| matches!(b, EventBody::Accepted { by, .. } if by.name == "Bob"),
    );
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    assert_eq!(alice.contact("Bob").relationship, Relationship::Contact);
    assert_eq!(delivery(&mut alice, &request), Some(Delivery::Delivered));

    bob.send("Alice", "welcome");
    let reply = alice.expect("Bob's message", |b| is_message(b, "Bob", "welcome"));
    alice.send("Bob", "thanks");
    bob.expect("Alice's message, no longer a request", |b| {
        is_message(b, "Alice", "thanks")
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
    alice.expect(
        "the relay stored the message",
        |b| matches!(b, EventBody::Sent { message_id } if *message_id == id),
    );

    // A directory where the vault writes its next checkpoint makes every
    // save fail, the way a full disk would, even for root.
    bob.reopen();
    let blocker = bob.home().join("checkpoint.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let frame = take_envelope_without_ack(&bob, &world.relay_url(), world.tls.clone());
    assert_eq!(
        bob.client().receive(&frame).disposition(),
        Disposition::Retry
    );
    assert!(bob.client().next_event().unwrap().is_none());
    bob.crash();

    std::fs::remove_dir(&blocker).unwrap();
    bob.reopen();
    bob.go_online();
    bob.expect("the redelivered message", |b| {
        is_message(b, "Alice", "survives a crash")
    });
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    assert_eq!(copies(&mut bob, "Alice", "survives a crash"), 1);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn host_crash_before_ack_redelivers_the_event() {
    let world = World::start();
    let (mut alice, mut bob) = paired(&world);
    let id = alice.send("Bob", "record me once");
    let first = bob.record_without_ack("Alice's message", |b| {
        is_message(b, "Alice", "record me once")
    });
    bob.crash();

    bob.reopen();
    let again = bob
        .client()
        .next_event()
        .unwrap()
        .expect("the unacknowledged event is redelivered");
    assert_eq!(again, first, "same id and body");
    assert!(
        !bob.record(&again),
        "the host already holds this id and keeps one copy"
    );
    bob.client().ack(&again.id).unwrap();
    assert!(bob.client().next_event().unwrap().is_none());
    assert_eq!(copies(&mut bob, "Alice", "record me once"), 1);

    bob.go_online();
    wait_until_delivered(&mut alice, &id);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn an_edit_a_delete_a_read_receipt_and_typing_cross_the_relay() {
    let world = World::start();
    let (mut alice, mut bob) = paired(&world);
    let alice_id = alice.member_id();
    let id = alice.send("Bob", "lunch at noon?");
    bob.expect("Alice's message", |b| {
        is_message(b, "Alice", "lunch at noon?")
    });
    let arrived = now_ms();

    let to_bob = alice.contact("Bob");
    alice
        .client()
        .edit_text(&to_bob, &id, "lunch at one?", None)
        .expect("edit");
    alice.kick();
    bob.expect("Alice's edit", |b| {
        matches!(b, EventBody::MessageEdited { from, message_id, text, .. }
            if from.member_id == alice_id && *message_id == id && text == "lunch at one?")
    });
    let original = Original {
        sender: &alice_id,
        recorded_at_ms: arrived,
        deleted: false,
        has_attachments: false,
    };
    let edit = MessageChange::Edit { empty_text: false };
    assert_eq!(change::check(edit, original, &alice_id, now_ms()), Ok(()));
    let late = arrived + EDIT_WINDOW_MS as i64 + 1;
    assert_eq!(
        change::check(edit, original, &alice_id, late),
        Err(MessageChangeRefusal::WindowClosed),
        "an edit arriving after 15 minutes is refused"
    );

    let to_alice = bob.contact("Alice");
    bob.client()
        .mark_read(&to_alice, std::slice::from_ref(&id))
        .expect("mark read");
    bob.kick();
    alice.expect("Bob's read receipt", |b| {
        matches!(b, EventBody::Read { by, message_ids, .. }
            if by.name == "Bob" && *message_ids == vec![id.clone()])
    });

    // The first signal only opens the connection, so a host repeats it.
    let started = Instant::now();
    while !alice.recorded().iter().any(|event| {
        matches!(&event.body, EventBody::Typing { from, typing: true } if from.name == "Bob")
    }) {
        assert!(started.elapsed() < DEADLINE, "Bob's typing never arrived");
        bob.client().set_typing(&to_alice, true).expect("typing");
        bob.kick();
        std::thread::sleep(Duration::from_secs(1));
    }

    alice
        .client()
        .delete_for_everyone(&to_bob, &id)
        .expect("delete");
    alice.kick();
    bob.expect("Alice's delete", |b| {
        matches!(b, EventBody::MessageDeleted { from, message_id, .. }
            if from.member_id == alice_id && *message_id == id)
    });
}
