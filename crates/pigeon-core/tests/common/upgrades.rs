// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Alice's group of devices, and what upgrading it takes.

use pigeon_core::{ClientCommand, Error, GroupId, wire_proto as proto};
use proto::GroupUpgradeStep as Step;

use super::chat::*;
use super::groups::*;
use super::linked::*;
use super::{COORDINATOR, TestIdentity};

pub const ALICE: u8 = 1;
pub const ALICE_TABLET: u8 = 2;
pub const BEN: u8 = 3;
pub const BEN_TABLET: u8 = 4;
pub const CARA: u8 = 6;
pub const DAN: u8 = 7;

/// Friends of Alice, whose apps are as old as the group that Alice made.
pub fn old_group(others: &[u8]) -> (Groups, GroupId) {
    let mut devices = alone(&[]);
    for seed in [&[ALICE], others].concat() {
        devices.enter(seed, client(seed));
    }
    for other in others {
        devices.befriend(ALICE, *other);
    }
    let mut world = Groups::with(devices);
    let group = world.create(ALICE, others);
    (world, group)
}

pub fn update(world: &mut Groups, seeds: &[u8]) {
    for seed in seeds {
        world.devices.relaunch_linked(*seed);
    }
}

pub fn everyone_writes(world: &mut Groups, group: GroupId, seeds: &[u8]) {
    for seed in seeds {
        world.say(*seed, group, "hello").unwrap();
        world.settle();
    }
}

pub fn start(world: &mut Groups, seed: u8, group: GroupId) -> Result<(), Error> {
    let coordinator = TestIdentity::new(COORDINATOR).root_public();
    world
        .devices
        .run(seed, |id| {
            ClientCommand::upgrade_group(id, group, coordinator)
        })
        .map(drop)
}

pub fn upgrade_of(world: &mut Groups, seed: u8, group: GroupId) -> proto::GroupUpgradeState {
    world.group(seed, group).unwrap().upgrade.unwrap()
}

pub fn step(world: &mut Groups, seed: u8, group: GroupId) -> Step {
    upgrade_of(world, seed, group).step()
}

pub fn waits_for(world: &mut Groups, seed: u8, group: GroupId) -> Vec<u8> {
    let waiting = upgrade_of(world, seed, group).waiting_identities;
    let seeds = world.devices.seeds();
    let is_waiting = |seed: &u8| waiting.contains(&root(*seed).to_vec());
    seeds.into_iter().filter(is_waiting).collect()
}

pub fn successor(world: &mut Groups, seed: u8, group: GroupId) -> GroupId {
    let known = upgrade_of(world, seed, group);
    assert_eq!(known.step(), Step::Upgraded, "on {seed}");
    let new = GroupId::from_bytes(known.other_group_id.try_into().unwrap());
    let back = upgrade_of(world, seed, new);
    assert_eq!(back.other_group_id, group.as_bytes(), "on {seed}");
    new
}

pub fn change(
    world: &mut Groups,
    seed: u8,
    command: impl FnOnce(String) -> Result<ClientCommand, Error>,
) {
    world.devices.run(seed, command).unwrap();
    world.settle();
}

/// Alice's tablet, linked by the phone, is a second member and an admin.
pub fn add_tablet(world: &mut Groups, group: GroupId) {
    world.devices.enter(ALICE_TABLET, linkable(ALICE_TABLET));
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    for add in [
        ClientCommand::add_group_member,
        ClientCommand::promote_group_admin,
    ] {
        change(world, ALICE, |id| add(id, group, root(ALICE_TABLET)));
    }
}

pub fn lose(world: &mut Groups, by: u8, lost: u8) {
    world.offline.push(lost);
    world.devices.unreachable.insert(lost);
    world.devices.unlink(by, lost, &[]).unwrap();
    world.settle();
}

pub fn assert_all_read(world: &mut Groups, group: GroupId, all: &[u8]) {
    for from in all {
        let text = format!("from {from}");
        world.say(*from, group, &text).unwrap();
        world.settle();
        for seed in all.iter().filter(|seed| *seed != from) {
            let texts = world.group_texts(*seed);
            assert!(texts.iter().any(|(_, read)| *read == text), "on {seed}");
        }
    }
}

pub fn assert_nothing_refused(world: &Groups) {
    let refused = &world.devices.refused;
    assert!(refused.is_empty(), "{refused:?}");
}
