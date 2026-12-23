// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group an earlier version stored goes on as a group of devices. `data/`
//! holds what commit df5f0ee8 stored for Alice, who made the group, and Ben:
//! a rename the relay has not ordered, and a message it has not taken. To
//! replace it, check out the version to hold on to, add this file with what that
//! version supports of the `common` harness, and run it with `--ignored`.

mod common;

use common::devices::*;
use common::directory::*;
use common::groups::*;
use common::{checkpoint, snapshot};
use pigeon_core::{ClientCommand, GroupId};
use prost::Message;

const ALICE: u8 = 1;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const ALICE_STATE: &[u8] = include_bytes!("data/group-alice.checkpoint");
const BEN_STATE: &[u8] = include_bytes!("data/group-ben.checkpoint");
const PLACE: &[u8] = include_bytes!("data/group.place");

fn stored() -> (Groups, GroupId) {
    let devices = Devices::stored(&[(ALICE, ALICE_STATE), (BEN, BEN_STATE)]);
    let mut world = Groups::with(devices);
    let group = snapshot(world.devices.client(ALICE)).groups.remove(0);
    let (sequence, head) = PLACE.split_at(8);
    world.resume(
        &group.coordination_id,
        u64::from_be_bytes(sequence.try_into().unwrap()),
        head.try_into().unwrap(),
    );
    (
        world,
        GroupId::from_bytes(group.group_id.try_into().unwrap()),
    )
}

#[test]
fn it_finishes_what_was_under_way_and_goes_on() {
    let (mut world, group) = stored();
    world.settle();
    assert!(
        world.devices.refused.is_empty(),
        "{:?}",
        world.devices.refused
    );
    for seed in [ALICE, BEN] {
        assert_eq!(world.group(seed, group).unwrap().name, "Hikers");
    }
    let texts = world.group_texts(ALICE);
    assert_eq!(texts, [(Vec::new(), "on its way".to_owned())]);
    world.say(ALICE, group, "after").unwrap();
    world.settle();
    let last = world.group_texts(BEN).pop();
    assert_eq!(last, Some((Vec::new(), "after".to_owned())));
}

#[test]
fn it_stays_a_group_of_devices() {
    let (mut world, group) = stored();
    world.settle();
    world.devices.join(BEN_TABLET, "ben");
    world
        .devices
        .publish(&signed("ben", 2, &[(BEN, 1), (BEN_TABLET, 2)]));
    world.sync(1);
    for seed in [ALICE, BEN] {
        assert!(world.group(seed, group).unwrap().persons.is_empty());
        assert_eq!(world.members(seed, group), [ALICE, BEN]);
    }

    world.devices.add(&[ALICE], "ben");
    let alice = signed("alice", 1, &[(ALICE, 1)]);
    world.devices.give(BEN_TABLET, &alice).unwrap();
    world.devices.add(&[BEN_TABLET], "alice");
    world.devices.send(ALICE, "ben", "m1", "hi").unwrap();
    world.settle();
    world
        .devices
        .run(ALICE, |id| {
            ClientCommand::add_group_member(id, group, root(BEN_TABLET))
        })
        .unwrap();
    world.settle();
    for seed in [ALICE, BEN, BEN_TABLET] {
        assert_eq!(world.members(seed, group), [ALICE, BEN, BEN_TABLET]);
    }
}

#[test]
#[ignore = "writes the state the other tests read"]
fn write_state() {
    let alice: (&str, &[u8]) = ("alice", &[ALICE]);
    let ben: (&str, &[u8]) = ("ben", &[BEN]);
    let mut world = Groups::of(&[alice, ben]);
    world.meet(alice, ben);
    let group = world.create(ALICE, &[BEN]);
    let coordination_id = snapshot(world.devices.client(ALICE)).groups[0]
        .coordination_id
        .clone();
    world
        .devices
        .run(ALICE, |id| ClientCommand::rename_group(id, group, "Hikers"))
        .unwrap();
    world.say(BEN, group, "on its way").unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(path, bytes).unwrap();
    };
    for (name, seed) in [("alice", ALICE), ("ben", BEN)] {
        let state = checkpoint(world.devices.client(seed)).encode_to_vec();
        write(&format!("group-{name}.checkpoint"), &state);
    }
    let (sequence, head) = world.place(&coordination_id);
    write(
        "group.place",
        &[sequence.to_be_bytes().as_slice(), &head].concat(),
    );
}
