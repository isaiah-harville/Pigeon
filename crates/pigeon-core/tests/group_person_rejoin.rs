// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Whether a device that left a group of persons may join it again.

mod common;

use common::directory::*;
use common::groups::*;
use pigeon_core::GroupId;

const ALICE: u8 = 1;
const ALICE_TABLET: u8 = 2;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const ALICE_NEW: u8 = 5;
const DAY_MS: i64 = 24 * 3600 * 1000;

fn walkers() -> (Groups, GroupId) {
    let alice: (&str, &[u8]) = ("alice", &[ALICE, ALICE_TABLET]);
    let ben: (&str, &[u8]) = ("ben", &[BEN, BEN_TABLET]);
    let mut world = Groups::of(&[alice, ben]);
    world.meet(alice, ben);
    let group = world.create(ALICE, &[BEN]);
    world.sync(1);
    (world, group)
}

#[test]
fn a_device_listed_again_joins_again() {
    let (mut world, group) = walkers();
    world.devices.publish(&signed("ben", 2, &[(BEN, 1)]));
    world.sync(2);
    assert_eq!(world.members(ALICE, group), [ALICE, ALICE_TABLET, BEN]);
    assert_eq!(world.members(BEN_TABLET, group), [ALICE, ALICE_TABLET, BEN]);

    world
        .devices
        .publish(&signed("ben", 3, &[(BEN, 1), (BEN_TABLET, 3)]));
    world.sync(3 + DAY_MS);
    let all = [ALICE, ALICE_TABLET, BEN, BEN_TABLET];
    assert_eq!(world.members(ALICE, group), all);
    assert_eq!(world.members(BEN_TABLET, group), all);
    world.say(BEN_TABLET, group, "back again").unwrap();
    world.settle();
    assert_eq!(
        world.group_texts(ALICE).last(),
        Some(&from("ben", "back again"))
    );
}

#[test]
fn it_joins_again_after_every_admin_device_it_knew_was_replaced() {
    let (mut world, group) = walkers();
    world.devices.publish(&signed("ben", 2, &[(BEN, 1)]));
    world.sync(2);

    world.devices.join(ALICE_NEW, "alice");
    let added = [(ALICE, 1), (ALICE_TABLET, 1), (ALICE_NEW, 2)];
    world
        .devices
        .give(ALICE_NEW, &signed("ben", 2, &[(BEN, 1)]))
        .unwrap();
    world.devices.publish(&signed("alice", 2, &added));
    world.sync(3);
    world
        .devices
        .publish(&signed("alice", 3, &[(ALICE_NEW, 2)]));
    world.sync(4 + DAY_MS);
    assert_eq!(world.members(BEN, group), [BEN, ALICE_NEW]);

    world
        .devices
        .publish(&signed("ben", 3, &[(BEN, 1), (BEN_TABLET, 3)]));
    world.sync(5 + 2 * DAY_MS);
    assert_eq!(
        world.members(BEN_TABLET, group),
        [BEN, BEN_TABLET, ALICE_NEW]
    );
}
