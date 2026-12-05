// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Large groups over a real group relay, through the client's groups API,
//! with Welcome drops (ADR 0005): the owner deposits one Welcome on its
//! authenticated group connection, and each new member fetches it by locator
//! on a socket of its own before it is a member.

use std::time::{Duration, Instant};

use pigeon_client::event::{EventBody, GroupChange};
use pigeon_client::relay::wire::MAX_CIPHERTEXT_CHARS;
use pigeon_e2e::group::{self, copies, created, is_text, GroupId};
use pigeon_e2e::{Peer, World};

/// New members besides the owner: enough that the group's Welcome is larger
/// than a relay mailbox entry, so no 1:1 chat could carry it.
const JOINERS: usize = 13;

/// How long the owner may take to build the group after its members
/// answered: in a debug build it takes most of the 25 s formation.
const FORMING: Duration = Duration::from_secs(120);

/// `thirteen_members_join_without_a_welcome_in_any_chat` in
/// `pigeon-core/tests/group_batched_creation.rs` in a debug build on an
/// Apple M5 Pro, the slowest of three runs: thirteen contacts and the same
/// formation, every message carried in process. Formation over the relay,
/// without the contacts, may take three times as long.
const IN_PROCESS_FORMATION: Duration = Duration::from_millis(27_260);

/// The owner sends a group text, and every member records it once.
fn everyone_hears_the_owner(owner: &Peer, members: &mut [Peer], group: &str) {
    let owner_id = owner.member_id();
    group::send(owner, group, "hello, flock");
    for member in members.iter_mut() {
        member.expect("the owner's group message", |b| {
            is_text(b, &owner_id, "hello, flock")
        });
    }
    for member in members.iter_mut() {
        assert_eq!(copies(member, &owner_id, "hello, flock"), 1);
    }
}

/// Every member is in the owner's roster once, and each member joined once,
/// with no member added by a later commit.
fn everyone_joined_once(owner: &mut Peer, members: &mut [Peer], group: &GroupId) {
    let roster = group::state(owner, group)
        .expect("the owner's group")
        .members;
    assert_eq!(roster.len(), JOINERS + 1, "roster {roster:?}");
    for member in members.iter_mut() {
        assert!(roster.contains(&member.member_id()));
        let joined = created(member).iter().filter(|id| *id == group).count();
        assert_eq!(joined, 1, "{} joined {joined} times", member.name());
    }
    for peer in std::iter::once(owner).chain(members.iter_mut()) {
        let added = peer
            .recorded()
            .iter()
            .filter(|event| {
                matches!(
                    &event.body,
                    EventBody::GroupChanged {
                        change: GroupChange::MemberAdded { .. },
                        ..
                    }
                )
            })
            .count();
        assert_eq!(
            added,
            0,
            "{} saw a member added after creation",
            peer.name()
        );
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_whose_welcome_exceeds_a_mailbox_entry_forms_over_the_relay() {
    let world = World::start();
    let mailboxes = world.another_relay("members");
    let (mut owner, mut members) = group::flock(&world, &mailboxes, JOINERS);

    let started = Instant::now();
    let mut joiners: Vec<&mut Peer> = members.iter_mut().collect();
    let group = group::create(&mut owner, &mut joiners, &world.relay_url());
    let formation = started.elapsed();
    eprintln!(
        "a group of {} formed over the relay in {formation:?}; in process: {IN_PROCESS_FORMATION:?}",
        JOINERS + 1,
    );

    let drops = world.relay.welcome_drops();
    assert_eq!(drops.len(), 1, "one Welcome drop for the whole group");
    eprintln!(
        "the Welcome drop is {} bytes; a mailbox entry holds {MAX_CIPHERTEXT_CHARS} base64 characters",
        drops[0]
    );
    assert!(
        drops[0] > MAX_CIPHERTEXT_CHARS,
        "the Welcome ({} bytes) would fit a mailbox entry; add joiners",
        drops[0]
    );
    everyone_joined_once(&mut owner, &mut members, &group);
    everyone_hears_the_owner(&owner, &mut members, &group);
    assert!(
        formation <= IN_PROCESS_FORMATION * 3,
        "formation over the relay took {formation:?}, over three times in process \
         ({IN_PROCESS_FORMATION:?})"
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn an_owner_that_restarts_while_the_group_forms_adds_no_member_twice() {
    let world = World::start();
    let mailboxes = world.another_relay("members");
    let (mut owner, mut members) = group::flock(&world, &mailboxes, JOINERS);
    let mut joiners: Vec<&mut Peer> = members.iter_mut().collect();

    group::start(&owner, &joiners, &world.relay_url());
    // Every join request has left, but no Sent event was acknowledged, so
    // the reopened owner sends each one again.
    owner.wait_until("every join request was stored", |client| {
        client.pending_deposits().is_ok_and(|left| left.is_empty())
    });
    owner.crash();
    owner.reopen();
    owner.go_online();
    // The owner made the group's commit and Welcome; it dies before its
    // members could join.
    owner.wait_until_within(
        FORMING,
        "the group exists on the owner's device",
        |client| client.groups().is_ok_and(|groups| !groups.is_empty()),
    );
    owner.crash();
    owner.reopen();
    owner.go_online();
    let group = group::joined(&mut owner, &mut joiners);

    assert_eq!(world.relay.welcome_drops().len(), 1, "one Welcome drop");
    everyone_joined_once(&mut owner, &mut members, &group);
    everyone_hears_the_owner(&owner, &mut members, &group);
}
