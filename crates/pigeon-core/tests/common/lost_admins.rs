// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group whose only admin's phone is lost.

use pigeon_core::{ClientCommand, Error, GroupId};

use super::directory::*;
use super::groups::*;

pub const ALICE: u8 = 1;
pub const ALICE_NEW: u8 = 2;
pub const BEN: u8 = 3;
pub const BEN_NEW: u8 = 4;
pub const CARA: u8 = 6;
pub const DAN: u8 = 7;
pub const REST: [u8; 3] = [BEN, CARA, DAN];

/// Alice, the only admin, makes a group with Ben, Cara and Dan.
pub fn walkers() -> (Groups, GroupId) {
    let people: [(&str, &[u8]); 4] = [
        ("alice", &[ALICE]),
        ("ben", &[BEN]),
        ("cara", &[CARA]),
        ("dan", &[DAN]),
    ];
    let mut world = Groups::of(&people);
    for other in &people[1..] {
        world.meet(people[0], *other);
    }
    let group = world.create(ALICE, &REST);
    world.sync(1);
    for seed in [ALICE, BEN, CARA, DAN] {
        world.devices.events(seed);
    }
    (world, group)
}

pub fn tell(world: &mut Groups, seeds: &[u8], list: &[u8]) {
    for seed in seeds {
        world.devices.give(*seed, list).unwrap();
    }
}

pub fn sync(world: &mut Groups, seeds: &[u8], now_ms: i64) {
    for _ in 0..8 {
        for seed in seeds {
            world.sync_on(*seed, now_ms);
        }
        world.settle();
    }
}

pub fn mailbox(world: &mut Groups, seed: u8, group: GroupId) -> Vec<u8> {
    world.group(seed, group).unwrap().coordination_id
}

pub fn rename(world: &mut Groups, seed: u8, group: GroupId) -> Result<(), Error> {
    let renamed = world
        .devices
        .run(seed, |id| ClientCommand::rename_group(id, group, "Runners"));
    world.settle();
    renamed.map(drop)
}

/// Alice's phone is lost, in someone else's hands, and the new one is listed.
pub fn replace_phone(world: &mut Groups) {
    world.offline.push(ALICE);
    world.devices.join(ALICE_NEW, "alice");
    for (name, seed) in [("ben", BEN), ("cara", CARA), ("dan", DAN)] {
        let list = signed(name, 1, &[(seed, 1)]);
        world.devices.give(ALICE_NEW, &list).unwrap();
        world.devices.add(&[ALICE_NEW], name);
    }
    let list = signed("alice", 2, &[(ALICE_NEW, 2)]);
    tell(world, &[BEN, CARA, DAN, ALICE_NEW], &list);
}
