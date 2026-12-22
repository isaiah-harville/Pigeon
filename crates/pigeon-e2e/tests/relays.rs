// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Relay failure and relay choice: a relay restart with deposits in flight,
//! peers on different relays, a card with more than one relay, and a user
//! moving from one relay to another.

use std::time::{Duration, Instant};

use pigeon_client::event::EventBody;
use pigeon_client::relay::host;
use pigeon_e2e::scenario::{
    copies, delivery, is_delivered, is_message, pair, wait_for_texts, wait_until_all_delivered,
    wait_until_delivered, Delivery,
};
use pigeon_e2e::World;

/// The hub's longest reconnect backoff, plus five seconds to reconnect and
/// hand over a stored envelope.
const REDELIVERY_BUDGET: Duration = Duration::from_secs(30 + 5);

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_relay_killed_with_deposits_in_flight_delivers_every_message_once_after_restart() {
    let mut world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    bob.go_offline();

    let stored = texts("stored");
    for text in &stored {
        alice.send("Bob", text);
    }
    alice.wait_until("the relay stored every message", |client| {
        client.pending_deposits().unwrap().is_empty()
    });

    // Sent and killed at once: some of these may reach the relay's disk
    // before it dies and some may not. Either way each must arrive once.
    let racing = texts("racing");
    for text in &racing {
        alice.send("Bob", text);
    }
    world.relay.kill();
    let down = texts("while down");
    for text in &down {
        alice.send("Bob", text);
    }
    assert!(!alice.client().pending_deposits().unwrap().is_empty());

    let restarted = Instant::now();
    world.relay.resume();
    bob.go_online();
    bob.expect(
        "a message the relay kept",
        |b| matches!(b, EventBody::Message { text, .. } if stored.contains(text)),
    );
    let first_redelivered = restarted.elapsed();
    eprintln!("relay restart to first redelivered message: {first_redelivered:?}");
    assert!(first_redelivered < REDELIVERY_BUDGET);

    let all: Vec<String> = [stored, racing, down].concat();
    wait_for_texts(&mut bob, "Alice", &all);
    wait_until_all_delivered(&mut alice, "Bob");
    for text in &all {
        assert_eq!(copies(&mut bob, "Alice", text), 1, "{text}");
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn peers_who_receive_on_different_relays_message_both_ways() {
    let world = World::start();
    let bobs = world.another_relay("bobs-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[bobs.url()]);
    pair(&mut alice, &mut bob);

    let hi = bob.send("Alice", "hi from the other relay");
    alice.expect("Bob's message", |b| {
        is_message(b, "Bob", "hi from the other relay")
    });
    bob.expect("Alice's receipt", |b| is_delivered(b, "Alice"));
    assert_eq!(delivery(&mut bob, &hi), Some(Delivery::Delivered));
    assert_eq!(alice.contact("Bob").relays, vec![bobs.url()]);
    assert_eq!(bob.contact("Alice").relays, vec![world.relay_url()]);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_card_with_two_relays_is_reached_while_its_first_relay_is_down() {
    let world = World::start();
    let mut first = world.another_relay("bobs-first-relay");
    let second = world.another_relay("bobs-second-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[first.url(), second.url()]);
    pair(&mut alice, &mut bob);

    let first_host = host(&first.url()).to_owned();
    first.relay.kill();
    bob.expect_status("the first relay going offline", |status| {
        status.starts_with(&format!("{first_host} offline"))
    });
    bob.forget_events();
    let id = alice.send("Bob", "via the second relay");
    bob.expect("Alice's message through the relay still up", |b| {
        is_message(b, "Alice", "via the second relay")
    });
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
    assert_eq!(delivery(&mut alice, &id), Some(Delivery::Delivered));

    // The first relay comes back holding whatever was queued for it; any
    // second copy must not show twice.
    first.relay.resume();
    bob.expect_status("the first relay again", |status| {
        status == format!("receiving on {first_host}")
    });
    alice.send("Bob", "after the first relay returned");
    bob.expect("Alice's next message", |b| {
        is_message(b, "Alice", "after the first relay returned")
    });
    assert_eq!(copies(&mut bob, "Alice", "via the second relay"), 1);
    assert_eq!(
        copies(&mut bob, "Alice", "after the first relay returned"),
        1
    );
}

/// Alice writes to someone who reads a relay she does not. Her KeyPackage
/// tells Bob where to answer, so his Welcome reaches her relay.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_request_reaches_someone_who_reads_another_relay() {
    let world = World::start();
    let bobs = world.another_relay("bobs-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[bobs.url()]);
    alice.add(&bob.card(), false);
    alice.go_online();
    bob.go_online();

    let id = alice.send("Bob", "hello from another relay");
    bob.expect("Alice's message request", |b| {
        is_request(b, "Alice", "hello from another relay")
    });
    bob.accept("Alice");
    alice.expect("Bob's acceptance", |b| {
        matches!(b, EventBody::Accepted { .. })
    });
    wait_until_delivered(&mut alice, &id);
}

/// Alice writes to someone she has never talked to whose card lists two
/// relays, the first of them down. Her KeyPackage must reach the second.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_first_keypackage_reaches_every_relay_on_the_card() {
    let world = World::start();
    let mut first = world.another_relay("bobs-first-relay");
    let second = world.another_relay("bobs-second-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[first.url(), second.url()]);
    first.relay.kill();
    bob.go_online();

    alice.add(&bob.card(), false);
    alice.go_online();
    alice.send("Bob", "hello while a relay is down");
    bob.expect("Alice's message request", |b| {
        is_request(b, "Alice", "hello while a relay is down")
    });
}

/// Bob moves from one relay to another the safe way: he reads both while
/// his contacts learn the new card, then drops the old one, which its
/// operator retires. Alice learns each card by scanning it again.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_user_who_moves_relays_keeps_every_message_and_shows_none_twice() {
    let world = World::start();
    let mut old = world.another_relay("bobs-old-relay");
    let new = world.another_relay("bobs-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[old.url()]);
    pair(&mut alice, &mut bob);

    bob.go_offline();
    alice.send("Bob", "sent while Bob was moving");
    alice.wait_until("the old relay stored it", |client| {
        client.pending_deposits().unwrap().is_empty()
    });
    bob.set_relays(&[old.url(), new.url()]);
    bob.go_online();
    bob.expect("the message on the old relay", |b| {
        is_message(b, "Alice", "sent while Bob was moving")
    });
    alice.add(&bob.card(), true);
    assert_eq!(alice.contact("Bob").relays, vec![old.url(), new.url()]);
    alice.send("Bob", "while Bob reads both");
    bob.expect("the message sent during the overlap", |b| {
        is_message(b, "Alice", "while Bob reads both")
    });

    bob.go_offline();
    bob.set_relays(&[new.url()]);
    bob.go_online();
    alice.add(&bob.card(), true);
    assert_eq!(alice.contact("Bob").relays, vec![new.url()]);
    old.relay.kill();

    alice.send("Bob", "after the move");
    bob.expect("the message on the new relay", |b| {
        is_message(b, "Alice", "after the move")
    });
    bob.send("Alice", "Bob's reply from the new relay");
    alice.expect("Bob's reply", |b| {
        is_message(b, "Bob", "Bob's reply from the new relay")
    });
    wait_until_all_delivered(&mut alice, "Bob");
    for text in [
        "sent while Bob was moving",
        "while Bob reads both",
        "after the move",
    ] {
        assert_eq!(copies(&mut bob, "Alice", text), 1, "{text}");
    }
}

/// Bob drops his old relay while Alice still has his old card, and she
/// writes to it before she hears of the move. Bob keeps reading the old
/// relay until Alice has acknowledged his new card and it is empty, so her
/// message arrives, and then he stops.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_sent_to_a_dropped_relay_is_still_delivered() {
    let world = World::start();
    let old = world.another_relay("bobs-old-relay");
    let new = world.another_relay("bobs-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[old.url()]);
    pair(&mut alice, &mut bob);

    bob.go_offline();
    bob.set_relays(&[new.url()]);
    let left_behind = alice.send("Bob", "sent to the old relay");
    alice.wait_until("the old relay stored it", |client| {
        client.pending_deposits().unwrap().is_empty()
    });

    bob.go_online();
    bob.expect("the message left on the old relay", |b| {
        is_message(b, "Alice", "sent to the old relay")
    });
    wait_until_delivered(&mut alice, &left_behind);
    let old_host = host(&old.url()).to_owned();
    bob.expect_status("Bob to stop reading the old relay", |status| {
        status.starts_with(&format!("stopped reading {old_host}"))
    });
    assert_eq!(alice.contact("Bob").relays, vec![new.url()]);

    let after = alice.send("Bob", "after the old relay was let go");
    bob.expect("the message on the new relay", |b| {
        is_message(b, "Alice", "after the old relay was let go")
    });
    wait_until_delivered(&mut alice, &after);
    assert_eq!(copies(&mut bob, "Alice", "sent to the old relay"), 1);
}

/// Bob moves to a new relay and his old one is shut down. Alice is told of
/// the move inside their chat and follows it without scanning anything, and
/// Bob keeps the trust level he had.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_relay_move_is_announced_and_contacts_follow_it() {
    let world = World::start();
    let mut old = world.another_relay("bobs-old-relay");
    let new = world.another_relay("bobs-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[old.url()]);
    pair(&mut alice, &mut bob);
    let before = alice.contact("Bob");

    bob.go_offline();
    bob.set_relays(&[new.url()]);
    bob.go_online();
    alice.expect("Bob's move", |b| {
        matches!(b, EventBody::ContactRelaysChanged { contact, relay_urls }
            if contact.name == "Bob" && *relay_urls == [new.url()])
    });
    let after = alice.contact("Bob");
    assert_eq!(after.relays, vec![new.url()]);
    assert_eq!(after.member_id, before.member_id);
    assert_eq!(after.name, before.name);
    assert_eq!(after.relationship, before.relationship);
    assert_eq!(after.trust, before.trust);

    old.relay.kill();
    let id = alice.send("Bob", "to the new relay");
    bob.expect("Alice's message on the new relay", |b| {
        is_message(b, "Alice", "to the new relay")
    });
    wait_until_delivered(&mut alice, &id);
}

fn is_request(body: &EventBody, from: &str, text: &str) -> bool {
    matches!(body, EventBody::Message { from: sender, text: said, request: true, .. }
        if sender.name == from && said == text)
}

fn texts(label: &str) -> Vec<String> {
    (1..=5).map(|i| format!("{label} {i}")).collect()
}
