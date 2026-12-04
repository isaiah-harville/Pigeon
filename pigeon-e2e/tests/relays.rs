// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Relay failure and relay choice: a relay restart with deposits in flight,
//! peers on different relays, a card with more than one relay, and a user
//! moving from one relay to another.

use std::time::{Duration, Instant};

use pigeon_client::engine::{Delivery, Notice};
use pigeon_client::relay::host;
use pigeon_e2e::scenario::{copies, delivered, delivery, is_message, pair};
use pigeon_e2e::{Peer, World};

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
    alice.wait_until("the relay stored every message", |engine| {
        engine.pending_deposits().unwrap().is_empty()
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
    assert!(!alice.engine().pending_deposits().unwrap().is_empty());

    let restarted = Instant::now();
    world.relay.resume();
    bob.go_online();
    bob.expect(
        "a message the relay kept",
        |n| matches!(n, Notice::Message { text, .. } if stored.contains(text)),
    );
    let first_redelivered = restarted.elapsed();
    eprintln!("relay restart to first redelivered message: {first_redelivered:?}");
    assert!(first_redelivered < REDELIVERY_BUDGET);

    let all: Vec<String> = [stored, racing, down].concat();
    wait_for_texts(&bob, "Alice", &all);
    wait_until_all_delivered(&alice, "Bob");
    for text in &all {
        assert_eq!(copies(&bob, "Alice", text), 1, "{text}");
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
    alice.expect("Bob's message", |n| {
        is_message(n, "Bob", "hi from the other relay")
    });
    bob.expect("Alice's receipt", |n| *n == delivered("Alice"));
    assert_eq!(delivery(&bob, "Alice", &hi), Some(Delivery::Delivered));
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
    bob.expect("Alice's message through the relay still up", |n| {
        is_message(n, "Alice", "via the second relay")
    });
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
    assert_eq!(delivery(&alice, "Bob", &id), Some(Delivery::Delivered));

    // The first relay comes back holding whatever was queued for it; any
    // second copy must not show twice.
    first.relay.resume();
    bob.expect_status("the first relay again", |status| {
        status == format!("receiving on {first_host}")
    });
    alice.send("Bob", "after the first relay returned");
    bob.expect("Alice's next message", |n| {
        is_message(n, "Alice", "after the first relay returned")
    });
    assert_eq!(copies(&bob, "Alice", "via the second relay"), 1);
    assert_eq!(copies(&bob, "Alice", "after the first relay returned"), 1);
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
    alice.wait_until("the old relay stored it", |engine| {
        engine.pending_deposits().unwrap().is_empty()
    });
    bob.set_relays(&[old.url(), new.url()]);
    bob.go_online();
    bob.expect("the message on the old relay", |n| {
        is_message(n, "Alice", "sent while Bob was moving")
    });
    alice.add(&bob.card(), true);
    assert_eq!(alice.contact("Bob").relays, vec![old.url(), new.url()]);
    alice.send("Bob", "while Bob reads both");
    bob.expect("the message sent during the overlap", |n| {
        is_message(n, "Alice", "while Bob reads both")
    });

    bob.go_offline();
    bob.set_relays(&[new.url()]);
    bob.go_online();
    alice.add(&bob.card(), true);
    assert_eq!(alice.contact("Bob").relays, vec![new.url()]);
    old.relay.kill();

    alice.send("Bob", "after the move");
    bob.expect("the message on the new relay", |n| {
        is_message(n, "Alice", "after the move")
    });
    bob.send("Alice", "Bob's reply from the new relay");
    alice.expect("Bob's reply", |n| {
        is_message(n, "Bob", "Bob's reply from the new relay")
    });
    wait_until_all_delivered(&alice, "Bob");
    for text in [
        "sent while Bob was moving",
        "while Bob reads both",
        "after the move",
    ] {
        assert_eq!(copies(&bob, "Alice", text), 1, "{text}");
    }
}

/// What happens today when Bob drops his old relay before Alice has his new
/// card: her message is stored on the relay he no longer reads, and it
/// waits there until he reads that relay again.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_sent_to_a_dropped_relay_waits_there_until_it_is_read_again() {
    let world = World::start();
    let old = world.another_relay("bobs-old-relay");
    let new = world.another_relay("bobs-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[old.url()]);
    pair(&mut alice, &mut bob);

    bob.go_offline();
    bob.set_relays(&[new.url()]);
    bob.go_online();
    let stranded = alice.send("Bob", "sent to the old relay");
    alice.wait_until("the old relay stored it", |engine| {
        engine.pending_deposits().unwrap().is_empty()
    });
    assert_eq!(delivery(&alice, "Bob", &stranded), Some(Delivery::Sent));

    alice.add(&bob.card(), true);
    alice.send("Bob", "sent to the new relay");
    bob.expect("the message on the new relay", |n| {
        is_message(n, "Alice", "sent to the new relay")
    });
    assert_eq!(copies(&bob, "Alice", "sent to the old relay"), 0);
    assert_eq!(delivery(&alice, "Bob", &stranded), Some(Delivery::Sent));

    bob.go_offline();
    bob.set_relays(&[new.url(), old.url()]);
    bob.go_online();
    bob.expect("the message left on the old relay", |n| {
        is_message(n, "Alice", "sent to the old relay")
    });
    let bob_id = alice.contact("Bob").member_id;
    alice.wait_until("Bob's receipt for it", |engine| {
        engine
            .history(&bob_id)
            .iter()
            .any(|entry| entry.id == stranded && entry.delivery == Some(Delivery::Delivered))
    });
    assert_eq!(copies(&bob, "Alice", "sent to the old relay"), 1);
}

fn texts(label: &str) -> Vec<String> {
    (1..=5).map(|i| format!("{label} {i}")).collect()
}

fn wait_for_texts(peer: &Peer, from: &str, texts: &[String]) {
    let member_id = peer.contact(from).member_id;
    peer.wait_until("every message arrived", |engine| {
        let history = engine.history(&member_id);
        texts
            .iter()
            .all(|text| history.iter().any(|entry| &entry.text == text))
    });
}

fn wait_until_all_delivered(peer: &Peer, to: &str) {
    let member_id = peer.contact(to).member_id;
    peer.wait_until("a receipt for every message", |engine| {
        engine
            .history(&member_id)
            .iter()
            .filter(|entry| entry.mine && !entry.system)
            .all(|entry| entry.delivery == Some(Delivery::Delivered))
    });
}
