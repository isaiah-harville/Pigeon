// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Changing a group's relay: to another address of the same relay, and to a
//! different relay after the old one stops ordering the group's changes.

use pigeon_client::event::{EventBody, GroupChange};
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::pair;
use pigeon_e2e::{Peer, World};

fn moved_to(body: &EventBody, url: &str) -> bool {
    matches!(body, EventBody::GroupChanged { change: GroupChange::RelayChanged { relay_url }, .. }
        if relay_url == url)
}

/// Alice and Bob exchange a group text each.
fn chat(alice: &mut Peer, bob: &mut Peer, group: &str, text: &str) {
    let (alice_id, bob_id) = (alice.member_id(), bob.member_id());
    group::send(alice, group, text);
    let there = bob.expect(text, |b| is_text(b, &alice_id, text));
    group::send(bob, group, text);
    let back = alice.expect(text, |b| is_text(b, &bob_id, text));
    eprintln!("latency: a group text {text}: {there:?}, and one back: {back:?}");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_follows_its_relay_to_a_new_address() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    chat(&mut alice, &mut bob, &group, "before the move");

    let address = world.another_address();
    let coordinator = alice.coordinator_key(&address.url());
    alice
        .client()
        .move_group(&group, &address.url(), coordinator)
        .expect("move the group");
    alice.kick();
    for peer in [&mut alice, &mut bob] {
        let waited = peer.expect("the move", |b| moved_to(b, &address.url()));
        eprintln!("latency: a group's move to a new address: {waited:?}");
    }
    chat(&mut alice, &mut bob, &group, "at the new address");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_recovers_on_another_relay_and_outlives_the_old_one() {
    let world = World::start();
    let mut old = world.another_relay("groups-old-relay");
    let new = world.another_relay("groups-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &old.url());
    chat(&mut alice, &mut bob, &group, "on the old relay");

    let coordinator = alice.coordinator_key(&new.url());
    let refused = alice.client().move_group(&group, &new.url(), coordinator);
    assert!(
        refused.is_err(),
        "another relay cannot continue the group's order"
    );
    alice
        .client()
        .recover_group(&group, &new.url(), coordinator)
        .expect("recover the group");
    alice.kick();
    for peer in [&mut alice, &mut bob] {
        let waited = peer.expect("the recovery", |b| moved_to(b, &new.url()));
        eprintln!("latency: a group's recovery on another relay: {waited:?}");
    }
    old.relay.kill();
    chat(&mut alice, &mut bob, &group, "on the new relay");
}

/// The state of a recovery the Pigeon app started before the core could
/// answer the new relay: everything for it still waits in the checkpoint.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_recovery_an_earlier_run_never_finished_ends_after_a_relaunch() {
    let world = World::start();
    let old = world.another_relay("groups-old-relay");
    let new = world.another_relay("groups-new-relay");
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &old.url());
    alice.go_offline();
    let coordinator = alice.coordinator_key(&new.url());
    alice
        .client()
        .recover_group(&group, &new.url(), coordinator)
        .expect("start the recovery");
    let busy = alice.client().rename_group(&group, "Swifts");
    assert!(
        busy.is_err(),
        "the unfinished recovery blocks other changes"
    );
    alice.crash();

    alice.reopen();
    alice.go_online();
    for peer in [&mut alice, &mut bob] {
        peer.expect("the recovery", |b| moved_to(b, &new.url()));
    }
    chat(&mut alice, &mut bob, &group, "after the relaunch");
    alice
        .client()
        .rename_group(&group, "Swifts")
        .expect("changes work again");
}
