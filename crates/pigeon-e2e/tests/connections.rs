// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! What a host sees of its relays, leaving a contact's relay, taking a push token back, following an
//! upload, and moving a client to another device.

use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_client::attachment::AttachmentMetadata;
use pigeon_client::client::Client;
use pigeon_client::event::EventBody;
use pigeon_client::relay::{probe, GroupRelayState, RelayState};
use pigeon_client::vault::Secret;
use pigeon_e2e::group;
use pigeon_e2e::scenario::{is_message, pair, wait_until_delivered};
use pigeon_e2e::{FakeApns, Peer, World, DEADLINE};

const TOKEN: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

fn eventually(what: &str, condition: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !condition() {
        assert!(started.elapsed() < DEADLINE, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn relay_and_group_states_follow_a_relay_down_and_up() {
    let mut world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    let url = world.relay_url();
    let online = |peer: &pigeon_e2e::Peer| {
        peer.hub().relay_states().get(&url) == Some(&RelayState::Online)
            && peer.hub().group_relay_states().get(&group) == Some(&GroupRelayState::Online)
    };
    eventually("both connections are up", || online(&alice));

    let runtime = tokio::runtime::Runtime::new().unwrap();
    let found = runtime.block_on(probe(&url, &world.tls)).expect("a probe");
    assert_eq!(found.protocol, 6);

    world.relay.kill();
    eventually("both connections are down", || {
        matches!(
            alice.hub().relay_states().get(&url),
            Some(RelayState::Offline { .. })
        ) && matches!(
            alice.hub().group_relay_states().get(&group),
            Some(GroupRelayState::Offline { .. })
        )
    });
    assert!(runtime.block_on(probe(&url, &world.tls)).is_err());
    world.relay.resume();
    eventually("both connections are up again", || online(&alice));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_contacts_relay_sees_the_connection_close_once_it_stored_a_message() {
    let world = World::start();
    let bobs = world.another_relay("bobs-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer_on("Bob", &[bobs.url()]);
    pair(&mut alice, &mut bob);
    let only_the_owner_is_connected = || {
        eventually("Bob's relay is left to Bob", || {
            bobs.proxy.relay_connections() == 1
        });
        eventually("Alice's relay is left to Alice", || {
            world.proxy.relay_connections() == 1
        });
    };
    only_the_owner_is_connected();

    let id = alice.send("Bob", "in and out");
    bob.expect("Alice's message", |b| is_message(b, "Alice", "in and out"));
    wait_until_delivered(&mut alice, &id);
    only_the_owner_is_connected();

    bob.go_offline();
    eventually("nobody is connected", || {
        bobs.proxy.relay_connections() == 0
    });
    alice.send("Bob", "while you are away");
    alice.wait_until("the relay stored it", |client| {
        client.pending_deposits().unwrap().is_empty()
    });
    eventually("Alice left again", || bobs.proxy.relay_connections() == 0);
}

/// A relay limits the connections of one address, so a client must not hold a
/// second one to a relay it shares with its contact.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_client_holds_one_connection_to_a_relay_it_shares_with_its_contact() {
    const BEFORE_ANY_SWEEP: Duration = Duration::from_secs(8);
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let id = alice.send("Bob", "on our relay");
    bob.expect("Alice's message", |b| {
        is_message(b, "Alice", "on our relay")
    });
    wait_until_delivered(&mut alice, &id);

    let stored = std::time::Instant::now();
    eventually("one connection each", || {
        world.proxy.relay_connections() == 2
    });
    assert!(
        stored.elapsed() < BEFORE_ANY_SWEEP,
        "{:?}",
        stored.elapsed()
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_push_token_taken_back_offline_stops_pushes_after_a_relaunch() {
    let apns = FakeApns::start();
    let world = World::start_with_push(&apns);
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    bob.set_push_token(Some(TOKEN));
    pair(&mut alice, &mut bob);
    bob.go_offline();
    alice.send("Bob", "with a push");
    assert!(apns.wait_for_push(DEADLINE), "the relay never pushed");

    bob.set_push_token(None);
    bob.crash();
    bob.reopen();
    assert_eq!(
        bob.client().relays_to_unregister(),
        [world.relay_url()],
        "the relay is still owed the news"
    );
    bob.go_online();
    bob.wait_until("the relay forgot the token", |client| {
        client.relays_to_unregister().is_empty()
    });
    bob.go_offline();
    // The relay pushes a mailbox at most once a second.
    std::thread::sleep(Duration::from_millis(1_100));
    apns.clear();
    alice.send("Bob", "without one");
    alice.wait_until("the relay stored it", |client| {
        client
            .pending_deposits()
            .is_ok_and(|deposits| deposits.is_empty())
    });
    assert!(!apns.wait_for_push(Duration::from_secs(3)));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_relay_the_user_moved_away_from_pushes_until_it_is_drained_and_never_after() {
    let apns = FakeApns::start();
    let world = World::start_with_push(&apns);
    let new = world.another_relay("bobs-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    bob.set_push_token(Some(TOKEN));
    pair(&mut alice, &mut bob);
    let old_card = bob.card();
    let write_to_old_relay = |name: &str| {
        let mut stranger = world.peer(name);
        stranger.add(&old_card, false);
        stranger.go_online();
        stranger.send("Bob", "to your old relay");
        stranger.wait_until("the old relay stored it", |client| {
            client
                .pending_deposits()
                .is_ok_and(|deposits| deposits.is_empty())
        });
    };
    let quiet_since_offline = |bob: &mut Peer| {
        bob.go_offline();
        // The relay pushes a mailbox at most once a second.
        std::thread::sleep(Duration::from_millis(1_100));
        apns.clear();
    };

    alice.go_offline();
    bob.go_offline();
    bob.set_relays(&[new.url()]);
    bob.go_online();
    eventually("Bob reads both relays", || {
        bob.hub().online_relays().len() == 2
    });
    quiet_since_offline(&mut bob);
    write_to_old_relay("Carol");
    assert!(apns.wait_for_push(DEADLINE), "no push while it is drained");

    alice.go_online();
    bob.go_online();
    alice.expect("Bob's move", |b| {
        matches!(b, EventBody::ContactRelaysChanged { .. })
    });
    bob.expect_status("Bob to stop reading the old relay", |status| {
        status.starts_with("stopped reading")
    });
    assert!(!bob.client().is_reading(&world.relay_url()));
    quiet_since_offline(&mut bob);
    write_to_old_relay("Dave");
    assert!(!apns.wait_for_push(Duration::from_secs(3)));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn an_upload_reports_its_progress() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let reports: Arc<Mutex<Vec<(u64, u64)>>> = Arc::default();
    let sink = reports.clone();
    let attachments = alice
        .attachments()
        .reporting(move |done, total| sink.lock().unwrap().push((done, total)));
    let bytes = vec![7; 2_500_000];
    let size = bytes.len() as u64;
    let to = alice.contact("Bob");
    let metadata = AttachmentMetadata {
        media_type: "application/octet-stream".into(),
        ..AttachmentMetadata::default()
    };
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(attachments.upload_to_contact(&to, &mut Cursor::new(bytes), &metadata))
        .expect("upload");
    let mib = 1024 * 1024;
    assert_eq!(
        *reports.lock().unwrap(),
        [(0, size), (mib, size), (2 * mib, size), (size, size)]
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_client_moved_to_another_device_goes_on_in_its_chats_and_groups() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    alice.go_offline();
    let state = alice.client().export_state().expect("export");
    bob.send("Alice", "while she moves");

    let home = tempfile::tempdir().unwrap();
    let moved =
        Client::import_state(home.path(), Secret::HostKey(&[5; 32]), None, &state).expect("import");
    let old_id = alice.member_id();
    alice.replace_client(moved);
    assert_eq!(alice.member_id(), old_id);
    alice.go_online();
    alice.expect("Bob's message on the new device", |b| {
        is_message(b, "Bob", "while she moves")
    });
    let id = alice.send("Bob", "from the new device");
    bob.expect("Alice's message", |b| {
        is_message(b, "Alice", "from the new device")
    });
    wait_until_delivered(&mut alice, &id);
    group::send(&alice, &group, "here too");
    bob.expect(
        "Alice's group text",
        |b| matches!(b, EventBody::GroupMessage { text, .. } if text == "here too"),
    );
}
