// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Joining a group whose first changes its relay has already deleted.

use std::time::Duration;

use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::{befriend, is_message};
use pigeon_e2e::{Peer, World};

const KEPT_FOR_SECS: u64 = 12;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn someone_who_joins_an_old_group_follows_its_changes_and_messages() {
    let world = World::start_with_changes_kept_for(KEPT_FOR_SECS);
    let mut alice = world.peer("Alice");
    alice.go_online();
    let [mut bob, mut carol] = ["Bob", "Carol"].map(|name| world.peer(name));
    for other in [&mut bob, &mut carol] {
        befriend(&mut alice, other);
    }
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    group::settled(&[&alice, &bob], &group, "the group", |_| true);
    std::thread::sleep(Duration::from_secs(KEPT_FOR_SECS + 2));

    add(&alice, &group, "Carol");
    group::settled(&[&alice, &bob, &carol], &group, "Carol joined", |state| {
        state.members.len() == 3
    });
    group::rename(&alice, &group, "Finches");
    alice.kick();
    group::settled(&[&alice, &bob, &carol], &group, "the new name", |state| {
        state.name == "Finches"
    });

    talk(&group, &mut alice, &mut bob, &mut carol);
}

/// Carol is away while Alice adds her, until the relay has deleted that change.
/// Then she does what her warning says.
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_member_who_is_warned_and_then_added_again_follows_the_group() {
    let world = World::start_with_changes_kept_for(KEPT_FOR_SECS);
    let mut alice = world.peer("Alice");
    alice.go_online();
    let [mut bob, mut carol] = ["Bob", "Carol"].map(|name| world.peer(name));
    for other in [&mut bob, &mut carol] {
        befriend(&mut alice, other);
    }
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    group::settled(&[&alice, &bob], &group, "the group", |_| true);

    carol.go_offline();
    add(&alice, &group, "Carol");
    alice.send("Carol", "look at the group");
    sent_everything(&alice);
    alice.go_offline();
    carol.go_online();
    carol.expect("Alice's text", |b| {
        is_message(b, "Alice", "look at the group")
    });
    sent_everything(&carol);
    carol.go_offline();
    alice.go_online();
    group::settled(&[&alice, &bob], &group, "Alice added Carol", |state| {
        state.members.len() == 3
    });
    std::thread::sleep(Duration::from_secs(KEPT_FOR_SECS + 2));
    group::rename(&alice, &group, "Finches");
    alice.kick();
    group::settled(&[&alice, &bob], &group, "the new name", |state| {
        state.name == "Finches"
    });
    carol.go_online();
    carol.expect("the warning", |b| {
        matches!(b, EventBody::GroupSecurityWarning { group_id, code: 3, .. } if *group_id == group)
    });

    remove(&alice, &group, &carol);
    group::settled(&[&alice, &bob], &group, "Carol is out", |state| {
        state.members.len() == 2
    });
    add(&alice, &group, "Carol");
    group::settled(&[&alice, &bob, &carol], &group, "Carol is back", |state| {
        state.members.len() == 3 && state.name == "Finches"
    });
    group::rename(&alice, &group, "Wrens");
    alice.kick();
    group::settled(&[&alice, &bob, &carol], &group, "a later name", |state| {
        state.name == "Wrens"
    });
    talk(&group, &mut alice, &mut bob, &mut carol);
}

fn add(admin: &Peer, group: &str, name: &str) {
    let contact = admin.contact(name);
    admin
        .client()
        .add_group_member(group, &contact)
        .expect("add a member");
    admin.kick();
}

fn remove(admin: &Peer, group: &str, member: &Peer) {
    admin
        .client()
        .remove_group_member(group, &member.member_id())
        .expect("remove a member");
    admin.kick();
}

fn sent_everything(peer: &Peer) {
    peer.wait_until("everything is on the relay", |client| {
        client.pending_deposits().expect("deposits").is_empty()
    });
}

fn talk(group: &str, alice: &mut Peer, bob: &mut Peer, carol: &mut Peer) {
    let (alice_id, carol_id) = (alice.member_id(), carol.member_id());
    group::send(alice, group, "welcome");
    carol.expect("Alice's text", |b| is_text(b, &alice_id, "welcome"));
    group::send(carol, group, "hello all");
    for peer in [alice, bob] {
        peer.expect("Carol's text", |b| is_text(b, &carol_id, "hello all"));
    }
}
