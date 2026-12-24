// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A person's devices in a group follow their signed device list, whoever
//! notices first (ADR 0018).

mod common;

use common::devices::*;
use common::directory::*;
use common::groups::*;
use common::{checkpoint, snapshot};
use pigeon_core::{ClientCommand, GroupId, wire_proto as proto};
use proto::GroupPolicyChangeKind as Kind;

const DAY_MS: i64 = 24 * 3600 * 1000;
const ALICE: u8 = 1;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const BEN_NEW: u8 = 5;

/// Alice owns a group with Ben, who has two devices in it.
fn walkers() -> (Groups, GroupId) {
    let ben: (&str, &[u8]) = ("ben", &[BEN, BEN_TABLET]);
    let mut world = Groups::of(&[("alice", &[ALICE]), ben]);
    world.meet(("alice", &[ALICE]), ben);
    let group = world.create(ALICE, &[BEN]);
    world.sync(1);
    assert_eq!(world.members(ALICE, group), [ALICE, BEN, BEN_TABLET]);
    for seed in [ALICE, BEN, BEN_TABLET] {
        world.devices.events(seed);
    }
    (world, group)
}

/// Ben's new device has chats with his others, and Alice has none with it.
fn ben_adds_a_device(world: &mut Groups) {
    world.devices.join(BEN_NEW, "ben");
    let list = signed("ben", 2, &[(BEN, 1), (BEN_TABLET, 1), (BEN_NEW, 2)]);
    world.devices.publish(&list);
    world
        .devices
        .give(BEN_NEW, &signed("alice", 1, &[(ALICE, 1)]))
        .unwrap();
    world.devices.send(BEN, "alice", "m-new", "hi").unwrap();
    world.settle();
}

#[test]
fn a_group_of_a_directorys_persons_skips_what_only_linked_people_show() {
    let (mut world, group) = walkers();
    world.tamper = Some(|candidate| {
        for evidence in &mut candidate.device_lists {
            evidence.linked_devices = vec![1];
        }
    });
    ben_adds_a_device(&mut world);
    world.sync(2);
    for seed in [BEN, BEN_TABLET] {
        let all = [ALICE, BEN, BEN_TABLET, BEN_NEW];
        assert_eq!(world.members(seed, group), all, "on {seed}");
    }
}

#[test]
fn a_device_added_mid_group_joins_and_everyone_is_told() {
    let (mut world, group) = walkers();
    ben_adds_a_device(&mut world);
    world.sync(2);

    assert!(
        world.devices.refused.is_empty(),
        "{:?}",
        world.devices.refused
    );
    for seed in [ALICE, BEN, BEN_TABLET, BEN_NEW] {
        let expected = [ALICE, BEN, BEN_TABLET, BEN_NEW];
        assert_eq!(world.members(seed, group), expected, "on {seed}");
    }
    let joined = [(Kind::DevicesChanged, BEN_NEW, false)];
    assert_eq!(world.device_notices(ALICE), joined);
    assert_eq!(world.device_notices(BEN), joined);
    world.say(BEN_NEW, group, "hello").unwrap();
    world.settle();
    assert_eq!(world.group_texts(ALICE), [from("ben", "hello")]);
}

#[test]
fn a_removal_does_not_wait_for_the_device_that_replaces_it() {
    let (mut world, group) = walkers();
    world.devices.join(BEN_NEW, "ben");
    world.devices.unreachable.insert(BEN_NEW);
    let list = signed("ben", 2, &[(BEN, 1), (BEN_NEW, 2)]);
    world.devices.publish(&list);
    world.sync(2);

    assert_eq!(world.members(ALICE, group), [ALICE, BEN]);
    let ben = world.person(ALICE, group, "ben");
    let missing = pigeon_core::MemberId::of(&root(BEN_NEW));
    assert_eq!(ben.missing_member_ids, [missing.as_bytes().to_vec()]);
    let notices = world.device_notices(ALICE);
    assert_eq!(notices, [(Kind::DevicesChanged, BEN_TABLET, true)]);
    assert!(world.say(BEN_TABLET, group, "still here").is_err());

    world.devices.unreachable.clear();
    world.sync(2 + DAY_MS);
    assert_eq!(world.members(ALICE, group), [ALICE, BEN, BEN_NEW]);
}

#[test]
fn a_member_asks_the_admins_once_a_day() {
    let (mut world, group) = walkers();
    let list = signed("ben", 2, &[(BEN, 1)]);
    world.devices.publish(&list);
    world.offline.push(ALICE);
    let ben = person("ben").to_bytes();
    let asks = |world: &mut Groups, now_ms| {
        world.sync_person(BEN, group, &ben, now_ms);
        let pending = snapshot(world.devices.client(BEN)).pending_outbound.len();
        world.settle();
        pending
    };
    assert_eq!(asks(&mut world, 2), 1);
    assert_eq!(asks(&mut world, 3), 0);
    let generation = world.devices.client(BEN).checkpoint_generation();
    assert_eq!(asks(&mut world, DAY_MS), 0);
    assert_eq!(
        world.devices.client(BEN).checkpoint_generation(),
        generation
    );
    assert_eq!(asks(&mut world, 2 + DAY_MS), 1);

    world.offline.clear();
    world.settle();
    world.sync(3 + DAY_MS);
    assert_eq!(world.members(BEN, group), [ALICE, BEN]);
    assert!(
        checkpoint(world.devices.client(BEN))
            .pending_group_devices
            .is_empty()
    );
}

#[test]
fn an_answer_from_one_device_asks_no_other_again() {
    const BEN_WATCH: u8 = 6;
    let (mut world, group) = walkers();
    ben_adds_a_device(&mut world);
    world.devices.join(BEN_WATCH, "ben");
    let all = [(BEN, 1), (BEN_TABLET, 1), (BEN_NEW, 2), (BEN_WATCH, 3)];
    let ben = person("ben").to_bytes();
    world.offline = vec![ALICE];
    world.devices.unreachable = [BEN_NEW].into();
    world.sync_person(BEN, group, &ben, 2);
    world.devices.publish(&signed("ben", 3, &all));
    world.devices.send(BEN, "alice", "m-watch", "hi").unwrap();
    world.settle();
    world.devices.unreachable = [BEN_NEW, BEN_WATCH].into();
    world.sync_person(BEN, group, &ben, 1000);
    let asked = |world: &mut Groups| {
        let state = checkpoint(world.devices.client(BEN));
        state.pending_group_devices[0].asked.clone()
    };
    let before = asked(&mut world);
    let times: Vec<_> = before.iter().map(|asked| asked.at_ms).collect();
    assert_eq!(times, [2, 1000]);

    world.devices.unreachable = [BEN_WATCH].into();
    world.settle();
    let state = checkpoint(world.devices.client(BEN));
    assert_eq!(state.pending_group_devices[0].materials.len(), 1);
    assert_eq!(asked(&mut world), before);
    assert!(
        state.pending_group_devices[0]
            .sent
            .iter()
            .all(|sent| sent.at_ms == 1000)
    );
}

#[test]
fn a_request_that_was_met_changes_nothing() {
    let (mut world, group) = walkers();
    let list = signed("ben", 2, &[(BEN, 1)]);
    world.devices.publish(&list);
    let ben = person("ben").to_bytes();
    world.sync_person(ALICE, group, &ben, 2);
    world.sync_person(BEN, group, &ben, 2);
    world.settle();
    let revision = world.group(ALICE, group).unwrap().policy_revision;
    world.sync(3);
    assert_eq!(world.group(ALICE, group).unwrap().policy_revision, revision);
    assert!(
        checkpoint(world.devices.client(ALICE))
            .pending_group_devices
            .is_empty()
    );
}

#[test]
fn a_device_an_older_one_rejects_leaves_the_group_for_good() {
    let (mut world, group) = walkers();
    ben_adds_a_device(&mut world);
    world.sync(2);
    world.devices.events(ALICE);
    let device = pigeon_core::MemberId::of(&root(BEN_NEW));
    world
        .devices
        .run(BEN, |id| ClientCommand::reject_device(id, device))
        .unwrap();
    world.settle();
    assert!(world.members(ALICE, group).contains(&BEN_NEW));
    world.say(BEN_NEW, group, "still here").unwrap();
    world.settle();
    let unattributed = (Vec::new(), "still here".to_owned());
    assert_eq!(world.group_texts(ALICE), [unattributed]);
    world.sync(3);

    assert_eq!(world.members(ALICE, group), [ALICE, BEN, BEN_TABLET]);
    let notices = world.device_notices(ALICE);
    assert_eq!(notices, [(Kind::DeviceRejected, BEN_NEW, false)]);
    world.sync(3 + DAY_MS);
    assert_eq!(world.members(ALICE, group), [ALICE, BEN, BEN_TABLET]);
}

#[test]
fn a_newer_device_cannot_reject_an_older_one() {
    let (mut world, group) = walkers();
    ben_adds_a_device(&mut world);
    world.sync(2);
    let device = pigeon_core::MemberId::of(&root(BEN));
    let refused = world
        .devices
        .run(BEN_NEW, |id| ClientCommand::reject_device(id, device));
    assert!(refused.is_err());
    world.sync(3);
    assert!(world.members(ALICE, group).contains(&BEN));
}

#[test]
fn an_admins_second_device_syncs_and_can_be_removed_by_the_first() {
    let alice: (&str, &[u8]) = ("alice", &[ALICE, 2]);
    let mut world = Groups::of(&[alice, ("ben", &[BEN, BEN_TABLET])]);
    world.meet(alice, ("ben", &[BEN, BEN_TABLET]));
    let group = world.create(ALICE, &[BEN]);
    world.sync(1);

    world.devices.publish(&signed("ben", 2, &[(BEN, 1)]));
    world.sync_on(2, 2);
    world.settle();
    assert_eq!(world.members(BEN, group), [ALICE, 2, BEN]);

    world.devices.publish(&signed("alice", 2, &[(2, 1)]));
    world.sync(3);
    assert_eq!(world.members(BEN, group), [2, BEN]);
    assert!(world.person(BEN, group, "alice").is_owner);
    world
        .devices
        .run(2, |id| ClientCommand::rename_group(id, group, "Hikers"))
        .unwrap();
    world.settle();
    assert_eq!(world.group(BEN, group).unwrap().name, "Hikers");
}

#[test]
fn two_devices_that_commit_the_same_change_agree() {
    let alice: (&str, &[u8]) = ("alice", &[ALICE, 2]);
    let mut world = Groups::of(&[alice, ("ben", &[BEN, BEN_TABLET])]);
    world.meet(alice, ("ben", &[BEN, BEN_TABLET]));
    let group = world.create(ALICE, &[BEN]);
    world.sync(1);

    world.devices.publish(&signed("ben", 2, &[(BEN, 1)]));
    world.sync_on(ALICE, 2);
    world.sync_on(2, 2);
    world.settle();
    let states: Vec<_> = [ALICE, 2, BEN]
        .map(|seed| world.group(seed, group).unwrap())
        .iter()
        .map(|state| (state.epoch, state.policy_revision))
        .collect();
    assert_eq!(states, [states[0]; 3]);
    world.say(2, group, "in step").unwrap();
    world.settle();
    assert_eq!(
        world.group_texts(BEN).last(),
        Some(&from("alice", "in step"))
    );
}

#[test]
fn a_device_joins_when_the_member_who_asked_for_it_goes_silent() {
    const CARA: u8 = 6;
    let everyone: [(&str, &[u8]); 3] = [("alice", &[ALICE]), ("ben", &[BEN]), ("cara", &[CARA])];
    let mut world = Groups::of(&everyone);
    world.meet(everyone[0], everyone[1]);
    world.meet(everyone[0], everyone[2]);
    world.meet(everyone[1], everyone[2]);
    let group = world.create(ALICE, &[BEN, CARA]);
    world.sync(1);
    world.devices.join(BEN_NEW, "ben");
    world
        .devices
        .publish(&signed("ben", 2, &[(BEN, 1), (BEN_NEW, 2)]));
    for (to, seed) in [("alice", ALICE), ("cara", CARA)] {
        world
            .devices
            .give(BEN_NEW, &signed(to, 1, &[(seed, 1)]))
            .unwrap();
        world
            .devices
            .send(BEN, to, &format!("m-{to}"), "hi")
            .unwrap();
    }
    world.devices.add(&[BEN_NEW], "cara");
    world.settle();
    let ben = person("ben").to_bytes();
    world.offline.push(ALICE);
    world.sync_person(CARA, group, &ben, 2);
    world.settle();
    world.sync_person(CARA, group, &ben, 2);
    world.settle();
    world.offline = vec![CARA];
    world.settle();
    world.sync_person(ALICE, group, &ben, 3);
    world.settle();
    assert!(world.members(ALICE, group).contains(&BEN_NEW));
    let joined = world.group(BEN_NEW, group);
    assert!(joined.is_some(), "the device has its Welcome");
}
