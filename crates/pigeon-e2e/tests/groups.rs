// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Group messages over a real group relay, through the client's groups API:
//! registration with admission work, capability authentication, appends,
//! fetches, coordinator ordering, and a relay restart.

use std::time::{Duration, Instant};

use pigeon_client::change::{self, MessageChange, MessageChangeRefusal, Original};
use pigeon_client::client::now_ms;
use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, copies, is_text, GroupId};
use pigeon_e2e::scenario::{is_delivered, is_message, pair};
use pigeon_e2e::{Peer, World};

/// Long enough for a duplicate to arrive after the first copy, if one were
/// coming: a wake and a fetch on loopback take milliseconds.
const DUPLICATE_WINDOW: Duration = Duration::from_secs(2);

/// Alice and Bob, and Alice and Carol, are paired; Alice creates a group of
/// the three on the world's relay and everyone has joined.
fn birds(world: &World) -> ([Peer; 3], GroupId) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    let mut carol = world.peer("Carol");
    pair(&mut alice, &mut bob);
    alice.add(&carol.card(), true);
    carol.add(&alice.card(), true);
    carol.go_online();
    alice.send("Carol", "first");
    carol.expect("Alice's first message", |b| is_message(b, "Alice", "first"));
    alice.expect("Carol's receipt", |b| is_delivered(b, "Carol"));
    let started = Instant::now();
    let group = group::create(&mut alice, &mut [&mut bob, &mut carol], &world.relay_url());
    eprintln!("group formed in {:?}", started.elapsed());
    ([alice, bob, carol], group)
}

/// Each peer sends `text` with its name, and every other peer receives each
/// one. Returns how long the last arrival took.
fn everyone_sends(peers: &mut [Peer; 3], group: &str, text: &str) -> Duration {
    let ids: Vec<String> = peers.iter().map(Peer::member_id).collect();
    let texts: Vec<String> = ["alice", "bob", "carol"]
        .iter()
        .map(|name| format!("{text} from {name}"))
        .collect();
    let started = Instant::now();
    let sent: Vec<String> = peers
        .iter()
        .zip(&texts)
        .map(|(peer, text)| group::send(peer, group, text))
        .collect();
    for (index, peer) in peers.iter_mut().enumerate() {
        for other in (0..3).filter(|other| *other != index) {
            let (from, text) = (&ids[other], &texts[other]);
            peer.expect(text, |b| is_text(b, from, text));
        }
        let id = &sent[index];
        peer.expect(
            "its own text's Sent event",
            |b| matches!(b, EventBody::Sent { message_id } if message_id == id),
        );
    }
    let elapsed = started.elapsed();
    std::thread::sleep(DUPLICATE_WINDOW);
    // A peer's own text is not reported back to it; each other text
    // arrives once.
    for (index, peer) in peers.iter_mut().enumerate() {
        for (sender, (id, text)) in ids.iter().zip(&texts).enumerate() {
            let recorded = copies(peer, id, text);
            let expected = usize::from(sender != index);
            assert_eq!(
                recorded, expected,
                "peer {index} recorded {recorded} copies of {text:?}"
            );
        }
    }
    elapsed
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn three_peers_each_receive_the_other_two_group_messages_exactly_once() {
    let world = World::start();
    let (mut peers, group) = birds(&world);
    let latency = everyone_sends(&mut peers, &group, "hello");
    eprintln!("latency: a group message from each of three peers to the other two: {latency:?}");
    let latency = everyone_sends(&mut peers, &group, "again");
    eprintln!("latency: a second round on open connections: {latency:?}");

    // One message at a time, Alice to the group as Bob sees it, against a
    // 1:1 reply from Alice to Bob over the same relay in the same run.
    let [alice, bob, carol] = &mut peers;
    let alice_id = alice.member_id();
    let mut group_latency = Vec::new();
    let mut reply_latency = Vec::new();
    for round in 0..LATENCY_ROUNDS {
        carol.forget_events();
        let text = format!("timed {round}");
        let started = Instant::now();
        group::send(alice, &group, &text);
        bob.expect(&text, |b| is_text(b, &alice_id, &text));
        group_latency.push(started.elapsed());
        let text = format!("1:1 timed {round}");
        let started = Instant::now();
        alice.send("Bob", &text);
        bob.expect(&text, |b| is_message(b, "Alice", &text));
        reply_latency.push(started.elapsed());
    }
    let (group_median, reply_median) = (median(group_latency), median(reply_latency));
    eprintln!(
        "latency: median of {LATENCY_ROUNDS}, one group message {group_median:?}, one 1:1 message {reply_median:?}"
    );
    assert!(
        group_median <= reply_median * 3,
        "a group message took {group_median:?}, over three times a 1:1 message ({reply_median:?})"
    );
}

const LATENCY_ROUNDS: usize = 7;

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_message_sent_while_the_relay_is_down_arrives_after_it_restarts() {
    let mut world = World::start();
    let (mut peers, group) = birds(&world);
    everyone_sends(&mut peers, &group, "before");

    world.relay.kill();
    group::send(&peers[0], &group, "while down");
    let restarted = Instant::now();
    world.relay.resume();
    let alice = peers[0].member_id();
    for peer in &mut peers[1..] {
        peer.expect("the message sent while the relay was down", |b| {
            is_text(b, &alice, "while down")
        });
    }
    eprintln!(
        "relay restart to the group message arriving everywhere: {:?}",
        restarted.elapsed()
    );
    std::thread::sleep(DUPLICATE_WINDOW);
    for peer in &mut peers[1..] {
        assert_eq!(copies(peer, &alice, "while down"), 1);
    }
    everyone_sends(&mut peers, &group, "after");
}

/// Alice promotes Bob through the coordinator, so the group has two admins.
/// Only the admins wait for each commit; Carol catches up on her own.
fn two_admins(world: &World) -> ([Peer; 3], GroupId) {
    let ([alice, bob, carol], group) = birds(world);
    group::settled(&[&alice], &group, "the creation's receipt", |_| true);
    group::promote(&alice, &group, &bob);
    alice.kick();
    group::settled(&[&alice, &bob], &group, "Bob's promotion", |state| {
        group::is_admin(state, &bob)
    });
    ([alice, bob, carol], group)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn two_admins_commit_at_once_and_every_peer_ends_on_one_order_with_both_changes() {
    let world = World::start();
    let ([mut alice, mut bob, carol], group) = two_admins(&world);
    let before = group::state(&alice, &group).expect("Alice's group");

    // Both admins stage their change offline, so neither is ordered before
    // the other is staged on the same epoch.
    alice.go_offline();
    bob.go_offline();
    group::rename(&alice, &group, "Swifts");
    group::promote(&bob, &group, &carol);
    let (at_alice, at_bob) = (
        group::state(&alice, &group).expect("Alice's group"),
        group::state(&bob, &group).expect("Bob's group"),
    );
    assert!(at_alice.change_pending && at_bob.change_pending);
    assert_eq!(
        (at_alice.epoch, at_bob.epoch),
        (before.epoch, before.epoch),
        "both admins commit on one epoch"
    );
    alice.go_online();
    bob.go_online();
    let peers = [&alice, &bob, &carol];
    let ordered = group::settled(
        &[&alice, &bob],
        &group,
        "the coordinator's order",
        |state| state.revision > before.revision,
    );
    let renamed = ordered.name == "Swifts";
    let promoted = group::is_admin(&ordered, &carol);
    assert!(
        renamed != promoted,
        "exactly one of two commits on one epoch lands (renamed {renamed}, promoted {promoted})"
    );
    assert_eq!(ordered.revision, before.revision + 1);

    if renamed {
        group::promote(&bob, &group, &carol);
        bob.kick();
    } else {
        group::rename(&alice, &group, "Swifts");
        alice.kick();
    }
    let both = group::settled(&peers, &group, "the losing change, retried", |state| {
        state.name == "Swifts" && group::is_admin(state, &carol)
    });
    assert_eq!(both.revision, before.revision + 2);
    eprintln!(
        "coordinator: {} landed first; epoch {} revision {} on every peer",
        if renamed {
            "the rename"
        } else {
            "the promotion"
        },
        both.epoch,
        both.revision
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_commit_made_while_the_relay_is_down_is_ordered_after_it_restarts() {
    let mut world = World::start();
    let ([alice, bob, carol], group) = two_admins(&world);
    let peers = [&alice, &bob, &carol];

    world.relay.kill();
    group::promote(&bob, &group, &carol);
    bob.kick();
    let restarted = Instant::now();
    world.relay.resume();
    group::settled(
        &peers,
        &group,
        "Carol's promotion after the restart",
        |state| group::is_admin(state, &carol),
    );
    eprintln!(
        "relay restart to a commit ordered on every peer: {:?}",
        restarted.elapsed()
    );

    group::rename(&alice, &group, "Swifts");
    alice.kick();
    group::settled(&peers, &group, "a rename on the restarted relay", |state| {
        state.name == "Swifts"
    });
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_member_offline_through_a_capability_replacement_catches_up_and_messages_both_ways() {
    let world = World::start();
    let ([mut alice, mut bob, mut carol], group) = birds(&world);
    group::settled(
        &[&alice, &bob, &carol],
        &group,
        "the creation's receipt",
        |_| true,
    );

    carol.go_offline();
    group::rename(&alice, &group, "Swifts");
    alice.kick();
    // Settled also waits until the relay holds the rename's capabilities.
    group::settled(
        &[&alice, &bob],
        &group,
        "the rename while Carol is away",
        |state| state.name == "Swifts",
    );

    let returned = Instant::now();
    carol.go_online();
    group::settled(
        &[&alice, &bob, &carol],
        &group,
        "Carol catching up on the rename",
        |state| state.name == "Swifts",
    );
    eprintln!(
        "a member back after a capability replacement caught up in {:?}",
        returned.elapsed()
    );

    let carol_id = carol.member_id();
    group::send(&carol, &group, "back again");
    for peer in [&mut alice, &mut bob] {
        peer.expect("Carol's message after catching up", |b| {
            is_text(b, &carol_id, "back again")
        });
    }
    let alice_id = alice.member_id();
    group::send(&alice, &group, "welcome back");
    carol.expect("Alice's message after Carol caught up", |b| {
        is_text(b, &alice_id, "welcome back")
    });
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn group_edits_deletes_read_receipts_and_typing_and_a_forged_edit_is_refused() {
    let world = World::start();
    let ([mut alice, mut bob, mut carol], group) = birds(&world);
    let (alice_id, bob_id, carol_id) = (alice.member_id(), bob.member_id(), carol.member_id());
    let id = group::send(&alice, &group, "meet at the park");
    for peer in [&mut bob, &mut carol] {
        peer.expect("Alice's text", |b| {
            is_text(b, &alice_id, "meet at the park")
        });
    }
    let original = Original {
        sender: &alice_id,
        recorded_at_ms: now_ms(),
        deleted: false,
        has_attachments: false,
    };
    let edit = MessageChange::Edit { empty_text: false };

    alice
        .client()
        .edit_group_text(&group, &id, "meet at the pier", None)
        .expect("edit");
    alice.kick();
    bob.expect("Alice's edit", |b| {
        matches!(b, EventBody::GroupMessageEdited { from, message_id, text, .. }
            if from.member_id == alice_id && *message_id == id && text == "meet at the pier")
    });
    assert_eq!(change::check(edit, original, &alice_id, now_ms()), Ok(()));

    // Carol edits Alice's message and writes Alice's member id into the
    // text. The event names Carol, MLS's authenticated sender, so it fails.
    carol
        .client()
        .edit_group_text(&group, &id, &alice_id, None)
        .expect("forged edit");
    carol.kick();
    bob.expect("Carol's forged edit", |b| {
        matches!(b, EventBody::GroupMessageEdited { from, message_id, .. }
            if from.member_id == carol_id && *message_id == id)
    });
    assert_eq!(
        change::check(edit, original, &carol_id, now_ms()),
        Err(MessageChangeRefusal::NotOriginalSender)
    );

    for reader in [&bob, &carol] {
        reader
            .client()
            .mark_group_read(&group, &[(alice_id.clone(), id.clone())])
            .expect("mark read");
        reader.kick();
    }
    for reader in [&bob_id, &carol_id] {
        alice.expect("a read receipt", |b| {
            matches!(b, EventBody::GroupRead { by, message_ids, .. }
                if by.member_id == *reader && *message_ids == vec![id.clone()])
        });
    }

    bob.client().set_group_typing(&group, true).expect("typing");
    bob.kick();
    alice.expect(
        "Bob typing",
        |b| matches!(b, EventBody::GroupTyping { from, typing: true, .. } if from.member_id == bob_id),
    );

    alice
        .client()
        .delete_group_message_for_everyone(&group, &id)
        .expect("delete");
    alice.kick();
    for peer in [&mut bob, &mut carol] {
        peer.expect("Alice's delete", |b| {
            matches!(b, EventBody::GroupMessageDeleted { from, message_id, .. }
                if from.member_id == alice_id && *message_id == id)
        });
    }
}
