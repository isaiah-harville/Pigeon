// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A suspended host: its relay pushes, a drain without the vault takes the
//! mailbox into the spool, and the host records each message once after it
//! resumes.

use std::time::Duration;

use pigeon_client::client::SpoolApplied;
use pigeon_client::relay::DrainReport;
use pigeon_client::spool::Spool;
use pigeon_e2e::scenario::{copies, is_message, pair, wait_for_texts, wait_until_all_delivered};
use pigeon_e2e::{drain_as_extension, envelope_within, FakeApns, Peer, World, DEADLINE};

const TOKEN: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

/// Alice and Bob paired; Bob registered his push token, then went offline
/// as iOS suspends an app. Pushes from the pairing are forgotten.
fn bob_suspended(world: &World, apns: &FakeApns) -> (Peer, Peer) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    bob.set_push_token(Some(TOKEN));
    pair(&mut alice, &mut bob);
    bob.go_offline();
    // The relay pushes a mailbox at most once a second.
    std::thread::sleep(Duration::from_millis(1_100));
    apns.clear();
    (alice, bob)
}

fn send_and_store(alice: &mut Peer, texts: &[String]) {
    for text in texts {
        alice.send("Bob", text);
    }
    alice.wait_until("the relay stored every message", |client| {
        client
            .pending_deposits()
            .is_ok_and(|deposits| deposits.is_empty())
    });
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_suspended_peer_is_woken_spools_and_records_each_message_once() {
    let apns = FakeApns::start();
    let world = World::start_with_push(&apns);
    let (mut alice, mut bob) = bob_suspended(&world, &apns);
    let spool_dir = tempfile::tempdir().unwrap();
    let spool = Spool::new(spool_dir.path().to_path_buf());
    let texts: Vec<String> = (1..=3).map(|n| format!("while suspended {n}")).collect();

    send_and_store(&mut alice, &texts);
    assert!(apns.wait_for_push(DEADLINE), "the relay never pushed");
    let woken = drain_as_extension(&bob, &spool, world.tls.clone());

    assert_eq!(
        woken,
        DrainReport {
            spooled: 3,
            unreachable: vec![]
        }
    );
    assert!(
        envelope_within(
            &bob,
            &world.relay_url(),
            world.tls.clone(),
            Duration::from_secs(2)
        )
        .is_none(),
        "the relay still holds an envelope it was acked for"
    );
    let applied = bob.client().receive_spool(&spool).unwrap();
    assert_eq!(
        applied,
        SpoolApplied {
            applied: 3,
            kept: 0
        }
    );
    bob.go_online();
    wait_for_texts(&mut bob, "Alice", &texts);
    wait_until_all_delivered(&mut alice, "Bob");

    let again = drain_as_extension(&bob, &spool, world.tls.clone());
    assert_eq!(again.spooled, 0);
    assert_eq!(
        bob.client().receive_spool(&spool).unwrap(),
        SpoolApplied::default()
    );
    for text in &texts {
        assert_eq!(copies(&mut bob, "Alice", text), 1, "{text}");
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_host_that_crashes_after_applying_a_spooled_entry_records_it_once() {
    let apns = FakeApns::start();
    let world = World::start_with_push(&apns);
    let (mut alice, mut bob) = bob_suspended(&world, &apns);
    let spool_dir = tempfile::tempdir().unwrap();
    let spool = Spool::new(spool_dir.path().to_path_buf());
    let text = "applied, then the host died".to_string();
    send_and_store(&mut alice, std::slice::from_ref(&text));
    assert!(apns.wait_for_push(DEADLINE), "the relay never pushed");
    assert_eq!(
        drain_as_extension(&bob, &spool, world.tls.clone()).spooled,
        1
    );
    let spooled = spool.entries().unwrap().remove(0).envelope;

    assert_eq!(bob.client().receive_spool(&spool).unwrap().applied, 1);
    bob.record_without_ack("the spooled message", |body| {
        is_message(body, "Alice", &text)
    });
    bob.crash();
    bob.reopen();
    // The crash came before the spool deleted the entry.
    spool.store(&spooled).unwrap();
    assert_eq!(bob.client().receive_spool(&spool).unwrap().applied, 1);
    bob.go_online();
    wait_until_all_delivered(&mut alice, "Bob");

    assert_eq!(copies(&mut bob, "Alice", &text), 1);
}
