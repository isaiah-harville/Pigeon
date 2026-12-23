// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group waits, and only that group, while a commit carries a device list
//! whose directory key this client's host has not pinned.

mod common;

use common::directory::*;
use common::groups::*;
use common::snapshot;
use pigeon_core::wire_proto as proto;
use pigeon_core::{ClientCommand, Error, GroupId, PinnedDirectory, SigningKeypair};
use proto::app_event::Body;

const ALICE: u8 = 1;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const CARA: u8 = 6;

fn next_key() -> SigningKeypair {
    SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED)
}

fn both_keys() -> PinnedDirectory {
    PinnedDirectory::new(DIRECTORY, vec![key().public_key(), next_key().public_key()]).unwrap()
}

/// Alice's group with Ben and Cara, and a second one with Cara alone. Everyone
/// but Cara has pinned the directory's next key too, which then signs a list
/// without Ben's tablet.
fn cara_misses_a_key() -> (Groups, GroupId, GroupId) {
    let alice: (&str, &[u8]) = ("alice", &[ALICE]);
    let ben: (&str, &[u8]) = ("ben", &[BEN, BEN_TABLET]);
    let cara: (&str, &[u8]) = ("cara", &[CARA]);
    let mut world = Groups::of(&[alice, ben, cara]);
    world.meet(alice, ben);
    world.meet(alice, cara);
    let group = world.create(ALICE, &[BEN, CARA]);
    let other = world.create(ALICE, &[CARA]);
    world.sync(1);
    for seed in [ALICE, BEN, BEN_TABLET] {
        world.devices.relaunch(seed, Some(both_keys()));
    }
    let without_tablet = list("ben", 2, &[(BEN, 1)]).sign(&next_key()).encode();
    for seed in [ALICE, BEN] {
        world.devices.give(seed, &without_tablet).unwrap();
    }
    for seed in [ALICE, BEN, CARA] {
        world.devices.events(seed);
    }
    world.sync(2);
    (world, group, other)
}

fn holds(events: &[Body]) -> usize {
    let is_hold = |event: &&Body| matches!(event, Body::GroupCommitHeld(_));
    events.iter().filter(is_hold).count()
}

#[test]
fn a_held_group_says_so_once_and_sends_nothing() {
    let (mut world, group, other) = cara_misses_a_key();
    assert_eq!(world.members(ALICE, group), [ALICE, BEN, CARA]);

    let state = world.group(CARA, group).unwrap();
    let held = state.held_commit.expect("the group is held");
    assert_eq!(held.account.unwrap().account, "ben");
    assert_eq!(world.members(CARA, group), [ALICE, BEN, BEN_TABLET, CARA]);
    assert_eq!(holds(&world.devices.events(CARA)), 1);

    assert!(matches!(
        world.say(CARA, group, "hello"),
        Err(Error::GroupHeld)
    ));
    let changed = world
        .devices
        .run(CARA, |id| ClientCommand::leave_group(id, group));
    assert!(matches!(changed, Err(Error::GroupHeld)));
    world.settle();
    assert_eq!(holds(&world.devices.events(CARA)), 0);

    world.say(CARA, other, "elsewhere").unwrap();
    world.settle();
    assert_eq!(world.group_texts(ALICE), [from("cara", "elsewhere")]);
}

#[test]
fn a_hold_survives_a_restart_and_ends_when_the_key_is_pinned() {
    let (mut world, group, _) = cara_misses_a_key();
    world.say(ALICE, group, "after the change").unwrap();
    world.settle();
    world.devices.relaunch(CARA, Some(pinned()));
    world.settle();
    assert!(world.group(CARA, group).unwrap().held_commit.is_some());
    assert!(world.group_texts(CARA).is_empty());

    world.devices.relaunch(CARA, Some(both_keys()));
    world.settle();
    assert!(world.group(CARA, group).unwrap().held_commit.is_none());
    assert_eq!(world.members(CARA, group), [ALICE, BEN, CARA]);
    assert_eq!(world.group_texts(CARA), [from("alice", "after the change")]);
    world.say(CARA, group, "back").unwrap();
    world.settle();
    assert_eq!(world.group_texts(BEN).last(), Some(&from("cara", "back")));
}

#[test]
fn a_client_that_pins_nothing_any_more_holds_its_groups_of_persons() {
    let (mut world, group, _) = cara_misses_a_key();
    world.devices.relaunch(CARA, None);
    world.settle();
    assert!(world.group(CARA, group).unwrap().held_commit.is_some());
    assert!(
        snapshot(world.devices.client(CARA))
            .pending_outbound
            .is_empty()
    );
}

#[test]
fn a_removed_device_gets_nothing_from_a_member_who_still_holds() {
    let (mut world, group, _) = cara_misses_a_key();
    world.devices.events(BEN_TABLET);
    let _ = world.say(CARA, group, "to the old members");
    let _ = world.devices.run(CARA, |id| {
        ClientCommand::flush_group_acknowledgements(id, None)
    });
    let sent = snapshot(world.devices.client(CARA)).pending_outbound;
    assert!(sent.is_empty(), "{sent:?}");
}

fn warnings(events: &[Body]) -> usize {
    let is_warning = |event: &&Body| matches!(event, Body::GroupSecurityWarning(_));
    events.iter().filter(is_warning).count()
}

fn refuse(world: &mut Groups, seed: u8, group: GroupId) {
    let held = world.group(seed, group).unwrap().held_commit.unwrap();
    let signer = held.signer_id;
    world
        .devices
        .run(seed, |id| {
            ClientCommand::refuse_group_commit(id, group, signer)
        })
        .unwrap();
}

#[test]
fn a_group_goes_on_without_an_admin_who_signs_a_list_with_a_made_up_key() {
    let everyone: [(&str, &[u8]); 3] = [
        ("alice", &[ALICE]),
        ("ben", &[BEN, BEN_TABLET]),
        ("cara", &[CARA]),
    ];
    let mut world = Groups::of(&everyone);
    world.meet(everyone[0], everyone[1]);
    world.meet(everyone[0], everyone[2]);
    let group = world.create(ALICE, &[BEN, CARA]);
    world.sync(1);
    world
        .devices
        .run(ALICE, |id| {
            ClientCommand::promote_group_admin(id, group, root(CARA))
        })
        .unwrap();
    world.settle();
    world.devices.relaunch(CARA, Some(both_keys()));
    let made_up = list("ben", 9, &[(BEN, 1)]).sign(&next_key()).encode();
    world.devices.give(CARA, &made_up).unwrap();
    for seed in [ALICE, BEN, BEN_TABLET] {
        world.devices.events(seed);
    }
    world.sync_on(CARA, 2);
    world.settle();

    let staying = [ALICE, BEN, BEN_TABLET];
    for seed in staying {
        assert!(world.group(seed, group).unwrap().held_commit.is_some());
        refuse(&mut world, seed, group);
        world.devices.relaunch(seed, Some(pinned()));
    }
    world.settle();
    for seed in staying {
        assert!(world.group(seed, group).unwrap().held_commit.is_none());
        assert_eq!(warnings(&world.devices.events(seed)), 1);
    }
    world
        .devices
        .run(ALICE, |id| {
            ClientCommand::remove_group_member(id, group, root(CARA))
        })
        .unwrap();
    world.settle();
    world.say(BEN_TABLET, group, "without her").unwrap();
    world.settle();
    assert_eq!(world.members(BEN, group), staying);
    assert_eq!(world.group_texts(ALICE), [from("ben", "without her")]);
}

#[test]
fn a_refusal_names_the_key_of_the_commit_that_waits() {
    let (mut world, group, other) = cara_misses_a_key();
    for (group, signer) in [(group, vec![9; 32]), (other, vec![9; 32])] {
        world
            .devices
            .run(CARA, |id| {
                ClientCommand::refuse_group_commit(id, group, signer)
            })
            .unwrap();
    }
    world.settle();
    let held = world.group(CARA, group).unwrap().held_commit.unwrap();
    assert!(!held.is_refused);
}
