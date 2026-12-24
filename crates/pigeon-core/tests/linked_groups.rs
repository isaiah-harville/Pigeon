// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Groups whose members are people with linked devices (ADR 0024).

mod common;

use common::chat::*;
use common::groups::*;
use common::linked::*;
use pigeon_core::{ClientCommand, GroupId};

const ALICE: u8 = 1;
const ALICE_TABLET: u8 = 2;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const CARA: u8 = 6;
const DAY_MS: i64 = 24 * 3600 * 1000;

fn friends(others: &[u8]) -> Groups {
    let mut devices = alone(&[ALICE, BEN, CARA]);
    for seed in others {
        devices.enter(*seed, linkable(*seed));
    }
    devices.befriend(ALICE, BEN);
    devices.befriend(ALICE, CARA);
    Groups::with(devices)
}

fn found(world: &mut Groups) -> GroupId {
    let group = world.create(ALICE, &[BEN, CARA]);
    world.sync(1);
    assert!(!world.group(ALICE, group).unwrap().persons.is_empty());
    group
}

fn assert_all_see(world: &mut Groups, group: GroupId, expected: &[u8]) {
    for seed in expected {
        assert_eq!(world.members(*seed, group), expected, "on {seed}");
    }
}

fn assert_none_refused(world: &Groups) {
    assert!(
        world.devices.refused.is_empty(),
        "{:?}",
        world.devices.refused
    );
}

fn assert_all_read(world: &mut Groups, group: GroupId, from: u8, readers: &[u8]) {
    let text = format!("from {from}");
    world.say(from, group, &text).unwrap();
    world.settle();
    for seed in readers.iter().filter(|seed| **seed != from) {
        let texts = world.group_texts(*seed);
        assert!(texts.iter().any(|(_, read)| *read == text), "on {seed}");
    }
}

fn rename(world: &mut Groups, seed: u8, group: GroupId) {
    world
        .devices
        .run(seed, |id| ClientCommand::rename_group(id, group, "Runners"))
        .unwrap();
    world.settle();
}

#[test]
fn a_group_founded_by_linked_people_takes_every_device_of_each() {
    let mut world = friends(&[ALICE_TABLET, BEN_TABLET]);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    world.devices.link(BEN, BEN_TABLET, BEN);
    let group = found(&mut world);
    let all = [ALICE, ALICE_TABLET, BEN, BEN_TABLET, CARA];
    assert_all_see(&mut world, group, &all);
    assert_none_refused(&world);
    assert_eq!(world.group(CARA, group).unwrap().persons.len(), 3);
    for from in all {
        assert_all_read(&mut world, group, from, &all);
    }
}

#[test]
fn a_plain_members_new_device_joins_with_no_one_approving_it() {
    let mut world = friends(&[BEN_TABLET]);
    let group = found(&mut world);
    world.devices.link(BEN, BEN_TABLET, BEN);
    world.sync(2);
    let all = [ALICE, BEN, BEN_TABLET, CARA];
    assert_all_see(&mut world, group, &all);
    assert_none_refused(&world);
    assert_eq!(world.group(CARA, group).unwrap().persons.len(), 3);
    assert_all_read(&mut world, group, BEN_TABLET, &all);
}

#[test]
fn the_owners_other_device_goes_on_when_the_owners_phone_is_lost() {
    let mut world = friends(&[ALICE_TABLET]);
    let group = found(&mut world);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    world.sync(2);
    assert_all_see(&mut world, group, &[ALICE, ALICE_TABLET, BEN, CARA]);

    world.offline.push(ALICE);
    world.devices.unreachable.insert(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.sync(3);
    let left = [ALICE_TABLET, BEN, CARA];
    assert_all_see(&mut world, group, &left);
    assert_all_read(&mut world, group, BEN, &left);
    rename(&mut world, ALICE_TABLET, group);
    assert_eq!(world.group(CARA, group).unwrap().name, "Runners");
}

#[test]
fn a_lost_phone_leaves_even_if_the_group_never_heard_of_the_other_device() {
    let mut world = friends(&[ALICE_TABLET]);
    let group = found(&mut world);
    world.offline.push(ALICE);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    world.devices.register(ALICE_TABLET, BEN);
    world.settle();
    world.devices.unreachable.insert(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.devices.settle();
    world.sync(2);
    world.sync(3 + DAY_MS);
    assert!(!world.members(BEN, group).contains(&ALICE));
    assert_all_see(&mut world, group, &[ALICE_TABLET, BEN, CARA]);
    rename(&mut world, ALICE_TABLET, group);
    assert_eq!(world.group(BEN, group).unwrap().name, "Runners");
}

#[test]
fn a_removed_device_reads_nothing_later_and_cannot_come_back() {
    let mut world = friends(&[BEN_TABLET]);
    world.devices.link(BEN, BEN_TABLET, BEN);
    let group = found(&mut world);
    world.offline.push(BEN);
    world.devices.unlink(BEN_TABLET, BEN, &[]).unwrap();
    world.sync(2);
    assert_eq!(world.members(ALICE, group), [ALICE, BEN_TABLET, CARA]);
    world.devices.events(BEN);

    world.say(ALICE, group, "after the phone left").unwrap();
    world.settle();
    world.offline.clear();
    world.settle();
    world.sync(3 + DAY_MS);
    let texts = world.group_texts(BEN);
    assert!(texts.is_empty(), "{texts:?}");
    assert_eq!(world.members(ALICE, group), [ALICE, BEN_TABLET, CARA]);

    let back = world.devices.run(ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(BEN))
    });
    world.settle();
    world.sync(4 + 2 * DAY_MS);
    assert!(!world.members(ALICE, group).contains(&BEN), "{back:?}");
}

#[test]
fn a_client_that_does_not_read_linked_devices_keeps_it_a_group_of_devices() {
    let mut devices = alone(&[ALICE, BEN]);
    devices.enter(CARA, client(CARA));
    devices.befriend(ALICE, BEN);
    devices.befriend(ALICE, CARA);
    let mut world = Groups::with(devices);
    let group = world.create(ALICE, &[BEN, CARA]);
    assert!(world.group(CARA, group).unwrap().persons.is_empty());
    assert_all_read(&mut world, group, CARA, &[ALICE, BEN, CARA]);
}

#[test]
fn every_member_learns_that_a_persons_devices_are_theirs() {
    let mut world = friends(&[ALICE_TABLET]);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    let group = found(&mut world);
    let persons = world.group(CARA, group).unwrap().persons;
    let alice = persons
        .iter()
        .find(|person| person.person_id == person_of(ALICE).to_bytes())
        .unwrap();
    assert_eq!(alice.device_identities.len(), 2, "{alice:?}");
    assert!(alice.is_confirmed);
}

#[test]
fn what_a_linked_group_knows_survives_a_restart() {
    let mut world = friends(&[ALICE_TABLET]);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    let group = found(&mut world);
    world.sync(2);
    for seed in [ALICE, ALICE_TABLET, BEN, CARA] {
        world.devices.relaunch_linked(seed);
    }
    world.offline.push(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.sync(3 + DAY_MS);
    assert_all_see(&mut world, group, &[ALICE_TABLET, BEN, CARA]);
}

#[test]
fn a_removed_owner_cannot_put_itself_back_or_change_the_group() {
    let mut world = friends(&[ALICE_TABLET]);
    world.devices.link(ALICE, ALICE_TABLET, ALICE);
    let group = found(&mut world);
    world.offline.push(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.sync(2);
    let left = [ALICE_TABLET, BEN, CARA];
    assert_all_see(&mut world, group, &left);

    let renamed = world
        .devices
        .run(ALICE, |id| ClientCommand::rename_group(id, group, "Mine"));
    world.offline.clear();
    world.settle();
    world.sync(3 + DAY_MS);
    assert_all_see(&mut world, group, &left);
    assert_ne!(world.group(BEN, group).unwrap().name, "Mine", "{renamed:?}");
    assert!(world.say(ALICE, group, "still me").is_err());
}

#[test]
fn a_lost_device_takes_what_it_linked_along_unless_that_is_kept() {
    let mut world = friends(&[BEN_TABLET, 5]);
    world.devices.link(BEN, BEN_TABLET, BEN);
    let group = found(&mut world);
    world.devices.link(BEN_TABLET, 5, BEN);
    world.sync(2);
    assert_all_see(&mut world, group, &[ALICE, BEN, BEN_TABLET, 5, CARA]);
    world.devices.unlink(BEN, BEN_TABLET, &[]).unwrap();
    world.sync(3 + DAY_MS);
    assert_all_see(&mut world, group, &[ALICE, BEN, CARA]);
}
