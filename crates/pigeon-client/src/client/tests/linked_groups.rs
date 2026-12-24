// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linked devices in groups of devices (ADR 0023).

use super::devices::Devices;
use super::group_world::GroupWorld;
use super::*;

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;
const CAROL: usize = 3;
const LAPTOP: usize = 4;

fn world() -> GroupWorld {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice", "Carol", "Mallory"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.befriend(PHONE, CAROL);
    devices.befriend(BOB, CAROL);
    devices.forget_events();
    GroupWorld::around(devices)
}

fn group_texts(world: &mut GroupWorld, index: usize) -> Vec<(String, bool)> {
    let events = world.devices.events(index).into_iter();
    let texts = events.filter_map(|event| match event {
        EventBody::GroupMessage { text, from, .. } => Some((text, from.is_me)),
        _ => None,
    });
    texts.collect()
}

fn admins(world: &mut GroupWorld, seen_by: usize) -> Vec<usize> {
    let admins = world.group(seen_by).unwrap().admins;
    let all = 0..world.devices.len();
    all.filter(|index| admins.contains(&world.devices.id(*index)))
        .collect()
}

#[test]
fn an_admins_new_device_joins_their_groups_and_is_an_admin() {
    let mut world = world();
    let group = world.found(PHONE, &[BOB]);
    world.devices.link(PHONE, TABLET);
    world.settle();
    for index in [PHONE, BOB, TABLET] {
        assert_eq!(world.members(index), [PHONE, BOB, TABLET]);
        assert_eq!(admins(&mut world, index), [PHONE, TABLET]);
    }

    world.devices.forget_events();
    world.devices.at(BOB).send_group_text(&group, "hi").unwrap();
    world
        .devices
        .at(PHONE)
        .send_group_text(&group, "yo")
        .unwrap();
    world.settle();
    let mut heard = group_texts(&mut world, TABLET);
    heard.sort();
    assert_eq!(heard, [("hi".into(), false), ("yo".into(), true)]);

    let tablet = world.devices.member(TABLET);
    world.devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    world.settle();
    assert_eq!(world.members(BOB), [PHONE, BOB]);
    assert_eq!(admins(&mut world, BOB), [PHONE]);
}

#[test]
fn what_an_admin_changes_about_a_new_device_stands() {
    let mut world = world();
    let group = world.found(PHONE, &[BOB]);
    world.devices.link(PHONE, TABLET);
    world.settle();
    let tablet = world.devices.id(TABLET);
    let phone = world.devices.at(PHONE);
    phone.remove_group_member(&group, &tablet).unwrap();
    world.settle();
    assert_eq!(world.members(BOB), [PHONE, BOB]);
}

#[test]
fn a_new_group_has_every_device_of_each_person() {
    let mut world = world();
    world.devices.link(PHONE, TABLET);
    world.found(BOB, &[PHONE]);
    assert_eq!(world.members(BOB), [PHONE, BOB, TABLET]);

    let mut world = self::world();
    world.devices.link(PHONE, TABLET);
    world.found(TABLET, &[BOB]);
    assert_eq!(world.members(BOB), [PHONE, BOB, TABLET]);
    assert_eq!(admins(&mut world, BOB), [PHONE, TABLET]);
}

#[test]
fn a_plain_members_new_device_joins_only_when_an_admin_adds_them_again() {
    let mut world = world();
    let group = world.found(BOB, &[PHONE]);
    world.devices.link(PHONE, TABLET);
    world.settle();
    assert_eq!(world.members(BOB), [PHONE, BOB]);
    let bob = world.devices.at(BOB);
    let alice = bob.resolve("alice").unwrap();
    bob.add_group_member(&group, &alice).unwrap();
    world.settle();
    assert_eq!(world.members(TABLET), [PHONE, BOB, TABLET]);
    let again = world.devices.at(BOB).add_group_member(&group, &alice);
    assert!(again.is_err());
}

#[test]
fn a_removed_device_is_taken_out_of_groups_by_any_admin() {
    let mut world = world();
    world.devices.link(PHONE, TABLET);
    let group = world.found(BOB, &[PHONE, CAROL]);
    assert_eq!(world.members(CAROL), [PHONE, BOB, TABLET, CAROL]);
    let tablet = world.devices.member(TABLET);
    let unlinked = world.devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    assert_eq!(unlinked.still_in_groups, std::slice::from_ref(&group));
    world.settle();
    assert_eq!(world.members(CAROL), [PHONE, BOB, CAROL]);

    world.devices.forget_events();
    world
        .devices
        .at(CAROL)
        .send_group_text(&group, "after")
        .unwrap();
    world.settle();
    assert!(group_texts(&mut world, TABLET).is_empty());
    assert_eq!(group_texts(&mut world, PHONE), [("after".into(), false)]);
}

#[test]
fn a_removed_owner_stays_in_the_group_and_the_user_is_told() {
    let mut world = world();
    let group = world.found(PHONE, &[BOB]);
    world.devices.link(PHONE, TABLET);
    world.settle();
    let phone = world.devices.member(PHONE);
    let unlinked = world.devices.at(TABLET).unlink_device(&phone, &[]).unwrap();
    assert_eq!(unlinked.still_in_groups, [group]);
    world.settle();
    assert_eq!(world.members(BOB), [PHONE, BOB, TABLET]);
}

#[test]
fn removing_someone_from_a_group_takes_out_all_their_devices() {
    let mut world = world();
    world.devices.link(PHONE, TABLET);
    let group = world.found(BOB, &[PHONE, CAROL]);
    let phone = world.devices.id(PHONE);
    world
        .devices
        .at(BOB)
        .remove_group_member(&group, &phone)
        .unwrap();
    world.settle();
    assert_eq!(world.members(CAROL), [BOB, CAROL]);
}

#[test]
fn a_device_that_a_thief_linked_leaves_the_groups_with_the_stolen_one() {
    let mut world = world();
    let group = world.found(BOB, &[PHONE, CAROL]);
    world.devices.link(TABLET, PHONE);
    let phone = world.devices.id(PHONE);
    world.devices.link(PHONE, LAPTOP);
    let bob = world.devices.at(BOB);
    let alice = bob.directory.contact(&phone).unwrap().clone();
    bob.add_group_member(&group, &alice).unwrap();
    world.settle();
    assert_eq!(world.members(CAROL), [PHONE, BOB, TABLET, CAROL, LAPTOP]);

    let phone = world.devices.member(PHONE);
    world.devices.at(TABLET).unlink_device(&phone, &[]).unwrap();
    world.settle();
    assert_eq!(world.members(CAROL), [BOB, TABLET, CAROL]);
}
