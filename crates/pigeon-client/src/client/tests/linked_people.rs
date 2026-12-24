// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Groups of linked people (ADR 0024).

use super::devices::Devices;
use super::group_world::GroupWorld;
use crate::event::{EventBody, GroupDeviceChange, PersonEvent};

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;
const CAROL: usize = 3;

fn world() -> GroupWorld {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice", "Carol"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.befriend(PHONE, CAROL);
    devices.befriend(BOB, CAROL);
    devices.forget_events();
    GroupWorld::around(devices)
}

fn texts(world: &mut GroupWorld, index: usize) -> Vec<String> {
    let events = world.devices.events(index).into_iter();
    let texts = events.filter_map(|event| match event {
        EventBody::GroupMessage { text, .. } => Some(text),
        _ => None,
    });
    texts.collect()
}

fn device_changes(world: &mut GroupWorld, index: usize) -> Vec<(String, GroupDeviceChange)> {
    let events = world.devices.events(index).into_iter();
    let changes = events.filter_map(|event| match event {
        EventBody::Person(PersonEvent::GroupDeviceChanged { device, change, .. }) => {
            Some((device, change))
        }
        _ => None,
    });
    changes.collect()
}

#[test]
fn a_plain_members_tablet_joins_as_the_same_member_and_everyone_is_told() {
    let mut world = world();
    let group = world.found(BOB, &[PHONE, CAROL]);
    world.devices.forget_events();
    world.devices.link(PHONE, TABLET);
    world.settle();
    for index in [PHONE, BOB, TABLET, CAROL] {
        assert_eq!(world.members(index), [PHONE, BOB, TABLET, CAROL], "{index}");
        let persons = world.group(index).unwrap().persons;
        assert_eq!(persons.len(), 3, "{index}");
        assert!(persons.iter().all(|person| person.is_confirmed), "{index}");
    }
    let joined = (world.devices.id(TABLET), GroupDeviceChange::Joined);
    assert_eq!(device_changes(&mut world, CAROL), [joined]);

    world
        .devices
        .at(CAROL)
        .send_group_text(&group, "hi")
        .unwrap();
    world.settle();
    assert_eq!(texts(&mut world, TABLET), ["hi"]);
}

#[test]
fn a_lost_phone_leaves_the_group_it_owns_and_the_tablet_goes_on_as_owner() {
    let mut world = world();
    let group = world.found(PHONE, &[BOB, CAROL]);
    world.devices.link(PHONE, TABLET);
    world.settle();
    world.off.insert(PHONE);
    let phone = world.devices.member(PHONE);
    let unlinked = world.devices.at(TABLET).unlink_device(&phone, &[]).unwrap();
    assert!(unlinked.still_in_groups.is_empty());
    world.settle();
    for index in [BOB, TABLET, CAROL] {
        assert_eq!(world.members(index), [BOB, TABLET, CAROL], "{index}");
    }
    world.devices.forget_events();
    world
        .devices
        .at(BOB)
        .send_group_text(&group, "after")
        .unwrap();
    world
        .devices
        .at(TABLET)
        .rename_group(&group, "Owls")
        .unwrap();
    world.off.clear();
    world.settle();
    assert_eq!(texts(&mut world, CAROL), ["after"]);
    assert_eq!(texts(&mut world, TABLET), ["after"]);
    assert!(texts(&mut world, PHONE).is_empty());
    assert_eq!(world.group(CAROL).unwrap().name, "Owls");
    assert_eq!(world.members(CAROL), [BOB, TABLET, CAROL]);
}

#[test]
fn a_plain_member_hears_where_a_lost_phone_still_reads_until_an_admin_is_online() {
    let mut world = world();
    world.devices.link(PHONE, TABLET);
    let group = world.found(BOB, &[PHONE, CAROL]);
    world.off.insert(BOB);
    let phone = world.devices.member(PHONE);
    let unlinked = world.devices.at(TABLET).unlink_device(&phone, &[]).unwrap();
    assert_eq!(unlinked.still_in_groups, [group]);
    world.settle();
    assert_eq!(world.members(CAROL), [PHONE, BOB, TABLET, CAROL]);
    world.off.clear();
    world.settle();
    assert_eq!(world.members(CAROL), [BOB, TABLET, CAROL]);
}

#[test]
fn removing_someone_takes_out_all_their_devices() {
    let mut world = world();
    world.devices.link(PHONE, TABLET);
    let group = world.found(BOB, &[PHONE, CAROL]);
    assert_eq!(world.members(CAROL), [PHONE, BOB, TABLET, CAROL]);
    let phone = world.devices.id(PHONE);
    let bob = world.devices.at(BOB);
    bob.remove_group_member(&group, &phone).unwrap();
    world.settle();
    assert_eq!(world.members(CAROL), [BOB, CAROL]);
    assert_eq!(world.members(BOB), [BOB, CAROL]);
}
