// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Membership and settings changes through the client's groups API over a
//! real group relay: add, promote, demote, rename, leave, remove, and
//! dissolve, each ordered by the relay coordinator and seen by the members.

use pigeon_client::client::{ClientError, GroupError};
use pigeon_client::event::{EventBody, GroupChange};
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::{is_delivered, is_message};
use pigeon_e2e::{Peer, World};

/// Alice and `other` swap cards in person and finish a first exchange.
fn befriend(alice: &mut Peer, other: &mut Peer) {
    let name = other.name().to_owned();
    alice.add(&other.card(), true);
    other.add(&alice.card(), true);
    other.go_online();
    alice.send(&name, "first");
    other.expect("Alice's first message", |b| is_message(b, "Alice", "first"));
    alice.expect("the receipt", |b| is_delivered(b, &name));
}

/// Waits until `peer` records the change `change` made by `by`.
fn sees(peer: &mut Peer, by: &Peer, change: GroupChange) {
    let by = by.member_id();
    let what = format!("{change:?}");
    peer.expect(&what, |b| {
        matches!(b, EventBody::GroupChanged { by: actor, change: seen, .. }
            if *actor == by && *seen == change)
    });
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn membership_changes_reach_every_member_in_coordinator_order() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    alice.go_online();
    let [mut bob, mut carol, mut dave] = ["Bob", "Carol", "Dave"].map(|name| world.peer(name));
    for other in [&mut bob, &mut carol, &mut dave] {
        befriend(&mut alice, other);
    }
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());

    for name in ["Carol", "Dave"] {
        let contact = alice.contact(name);
        alice
            .client()
            .add_group_member(&group, &contact)
            .expect("invitations do not wait for each other");
    }
    alice.kick();
    // Either may answer first. The core adds the other once Alice's host has
    // acknowledged the first addition.
    for member in [carol.member_id(), dave.member_id()] {
        alice.expect("both additions", |b| {
            matches!(b, EventBody::GroupChanged { change: GroupChange::MemberAdded { member: added }, .. }
                if *added == member)
        });
    }
    carol.expect(
        "Carol joined",
        |b| matches!(b, EventBody::GroupCreated { group_id, .. } if *group_id == group),
    );
    let carol_id = carol.member_id();
    sees(
        &mut bob,
        &alice,
        GroupChange::MemberAdded {
            member: carol_id.clone(),
        },
    );
    dave.expect(
        "Dave joined",
        |b| matches!(b, EventBody::GroupCreated { group_id, .. } if *group_id == group),
    );
    let dave_id = dave.member_id();
    sees(
        &mut bob,
        &alice,
        GroupChange::MemberAdded {
            member: dave_id.clone(),
        },
    );

    group::settled(
        &[&alice, &bob, &carol, &dave],
        &group,
        "both additions",
        |state| state.members.len() == 4,
    );

    group::send(&carol, &group, "hello from Carol");
    for peer in [&mut alice, &mut bob, &mut dave] {
        peer.expect("Carol's text", |b| {
            is_text(b, &carol_id, "hello from Carol")
        });
    }

    group::promote(&alice, &group, &carol);
    alice.kick();
    sees(
        &mut bob,
        &alice,
        GroupChange::AdminPromoted {
            member: carol_id.clone(),
        },
    );
    alice
        .client()
        .demote_group_admin(&group, &carol_id)
        .expect("demote Carol");
    alice.kick();
    sees(
        &mut bob,
        &alice,
        GroupChange::AdminDemoted {
            member: carol_id.clone(),
        },
    );
    group::rename(&alice, &group, "Swifts");
    alice.kick();
    sees(
        &mut dave,
        &alice,
        GroupChange::Renamed {
            name: "Swifts".into(),
        },
    );

    carol.client().leave_group(&group).expect("Carol leaves");
    carol.kick();
    assert!(group::state(&carol, &group).expect("Carol's group").leaving);
    sees(
        &mut bob,
        &carol,
        GroupChange::MemberLeft {
            member: carol_id.clone(),
        },
    );

    group::settled(
        &[&alice, &bob, &dave],
        &group,
        "Carol's departure",
        |state| state.members.len() == 3,
    );
    alice
        .client()
        .remove_group_member(&group, &dave_id)
        .expect("remove Dave");
    alice.kick();
    sees(
        &mut dave,
        &alice,
        GroupChange::MemberRemoved {
            member: dave_id.clone(),
        },
    );
    sees(
        &mut bob,
        &alice,
        GroupChange::MemberRemoved { member: dave_id },
    );
    let after = group::settled(&[&alice, &bob], &group, "the removals", |state| {
        state.members.len() == 2
    });
    assert_eq!(after.name, "Swifts");

    alice.client().dissolve_group(&group).expect("dissolve");
    alice.kick();
    sees(&mut bob, &alice, GroupChange::Dissolved);
    assert!(matches!(
        bob.client().send_group_text(&group, "anyone?"),
        Err(ClientError::Group(GroupError::Inactive))
    ));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_member_who_is_removed_and_added_again_follows_later_changes_and_messages() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    alice.go_online();
    let [mut bob, mut carol] = ["Bob", "Carol"].map(|name| world.peer(name));
    for other in [&mut bob, &mut carol] {
        befriend(&mut alice, other);
    }
    let group = group::create(&mut alice, &mut [&mut bob, &mut carol], &world.relay_url());
    let (alice_id, bob_id) = (alice.member_id(), bob.member_id());
    alice
        .client()
        .remove_group_member(&group, &bob_id)
        .expect("remove Bob");
    alice.kick();
    sees(
        &mut bob,
        &alice,
        GroupChange::MemberRemoved {
            member: bob_id.clone(),
        },
    );
    group::settled(&[&alice, &carol], &group, "the removal", |state| {
        state.members.len() == 2
    });
    let contact = alice.contact("Bob");
    alice
        .client()
        .add_group_member(&group, &contact)
        .expect("add Bob again");
    alice.kick();
    group::settled(&[&alice, &bob, &carol], &group, "Bob is back", |state| {
        state.members.len() == 3
    });

    group::rename(&alice, &group, "Finches");
    alice.kick();
    group::settled(&[&alice, &bob, &carol], &group, "the new name", |state| {
        state.name == "Finches"
    });

    group::send(&alice, &group, "welcome back");
    bob.expect("Alice's text", |b| is_text(b, &alice_id, "welcome back"));
    group::send(&bob, &group, "glad to be back");
    for peer in [&mut alice, &mut carol] {
        peer.expect("Bob's text", |b| is_text(b, &bob_id, "glad to be back"));
    }
}
