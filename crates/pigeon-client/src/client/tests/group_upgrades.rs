// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host is told about upgrading a group of devices (ADR 0024). The upgrade
//! itself takes a second relay mailbox, so `pigeon-e2e` runs it.

use super::devices::Devices;
use super::group_world::GroupWorld;
use super::*;
use crate::client::GroupUpgradeStep as Step;

const ALICE: usize = 0;
const BOB: usize = 1;
/// Someone whose app does not read linked devices.
const OLGA: usize = 2;

fn world(others: &[usize]) -> (GroupWorld, String) {
    let mut devices = Devices::alone(&["Alice", "Bob", "Olga"]);
    for index in [ALICE, BOB] {
        devices.at(index).read_linked_devices().unwrap();
    }
    for other in others {
        devices.befriend(ALICE, *other);
    }
    devices.forget_events();
    let mut world = GroupWorld::around(devices);
    let group = world.found(ALICE, others);
    (world, group)
}

fn start(world: &mut GroupWorld, index: usize, group: &str) -> Result<(), ClientError> {
    let key = world.coordinator.key.public_key();
    world.devices.at(index).upgrade_group(group, key)
}

fn step(world: &mut GroupWorld, index: usize, group: &str) -> Step {
    world.devices.at(index).group_upgrade(group).unwrap().step
}

#[test]
fn the_owner_is_told_whose_app_cannot_follow_and_can_change_their_mind() {
    let (mut world, group) = world(&[BOB, OLGA]);
    for index in [BOB, OLGA] {
        let client = world.devices.at(index);
        client.send_group_text(&group, "hi").unwrap();
        world.settle();
    }
    let olga = world.devices.id(OLGA);
    let upgrade = world.devices.at(ALICE).group_upgrade(&group).unwrap();
    assert_eq!((upgrade.step, upgrade.can_cancel), (Step::Ready, false));
    assert_eq!(upgrade.waiting_for, std::slice::from_ref(&olga));
    assert_eq!(upgrade.other_group, None);

    start(&mut world, ALICE, &group).unwrap();
    start(&mut world, ALICE, &group).unwrap();
    world.settle();
    let upgrade = world.devices.at(ALICE).group_upgrade(&group).unwrap();
    assert_eq!((upgrade.step, upgrade.can_cancel), (Step::Started, true));
    assert_eq!(upgrade.waiting_for, [olga]);
    assert_eq!(step(&mut world, BOB, &group), Step::NotAllowed);
    let bob = world.devices.at(BOB);
    bob.send_group_text(&group, "still here").unwrap();

    let alice = world.devices.at(ALICE);
    alice.cancel_group_upgrade(&group).unwrap();
    assert_eq!(step(&mut world, ALICE, &group), Step::Ready);
}

#[test]
fn only_the_owner_can_upgrade_a_group_and_only_one_of_devices() {
    let (mut world, group) = world(&[BOB, OLGA]);
    assert_eq!(step(&mut world, BOB, &group), Step::NotAllowed);
    let refused = start(&mut world, BOB, &group).unwrap_err();
    assert!(matches!(
        refused,
        ClientError::Group(GroupError::NotPermitted)
    ));

    let (mut world, group) = self::world(&[BOB]);
    assert_eq!(step(&mut world, ALICE, &group), Step::NotNeeded);
    let refused = start(&mut world, ALICE, &group).unwrap_err();
    assert!(matches!(refused, ClientError::NotAllowed(_)), "{refused}");
    let unknown = world.devices.at(ALICE).group_upgrade("00").unwrap_err();
    assert!(matches!(
        unknown,
        ClientError::Group(GroupError::UnknownGroup(_))
    ));
}
