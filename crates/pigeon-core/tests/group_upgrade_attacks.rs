// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Members and lost devices that get in the way of an upgrade.

mod common;

use common::chat::*;
use common::groups::*;
use common::linked::*;
use common::upgrades::*;
use pigeon_core::wire_proto::{self as proto, GroupUpgradeStep as Step};
use pigeon_core::{ClientCommand, GroupId};

/// The phone owns the group, and the tablet, which linked it, is an admin. Ben and
/// Cara know only the phone.
fn phone_and_tablet(phone: u8, tablet: u8) -> (Groups, GroupId) {
    let mut devices = alone(&[phone, BEN, CARA]);
    devices.befriend(phone, BEN);
    devices.befriend(phone, CARA);
    let mut world = Groups::with(devices);
    for old in [phone, BEN, CARA] {
        let client = common::checkpoint(world.devices.client(old));
        world.devices.enter(old, launched(client, old));
    }
    let group = world.create(phone, &[BEN, CARA]);
    update(&mut world, &[phone, BEN, CARA]);
    world.devices.enter(tablet, linkable(tablet));
    world.devices.link(tablet, phone, tablet);
    for add in [
        ClientCommand::add_group_member,
        ClientCommand::promote_group_admin,
    ] {
        change(&mut world, phone, |id| add(id, group, root(tablet)));
    }
    everyone_writes(&mut world, group, &[phone, tablet, BEN, CARA]);
    (world, group)
}

/// Cara is in both groups. In her own one she offered the id of Alice's new group.
#[test]
fn an_offer_elsewhere_with_the_same_id_keeps_nobody_out_of_the_new_group() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.befriend(CARA, BEN);
    let elsewhere = world.create(CARA, &[ALICE, BEN]);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline = vec![CARA];
    start(&mut world, ALICE, group).unwrap();
    world.settle();

    let state = common::checkpoint(world.devices.client(ALICE));
    let new_id = state.pending_group_upgrades[0].new_group_id.clone();
    for seed in [ALICE, BEN] {
        let mut state = common::checkpoint(world.devices.client(seed));
        let place = |id: GroupId| {
            let mut groups = state.groups.iter();
            groups
                .position(|one| one.group_id == id.as_bytes())
                .unwrap()
        };
        let forged = place(elsewhere);
        state.groups[forged].upgrade = Some(proto::StoredGroupUpgrade {
            new_group_id: new_id.clone(),
            upgraded_by: member(CARA).as_bytes().to_vec(),
            ..Default::default()
        });
        let forged = state.groups.remove(forged);
        state.groups.insert(0, forged);
        world.devices.enter(seed, launched(state, seed));
        update(&mut world, &[seed]);
    }

    world.offline.clear();
    world.settle();
    let new = successor(&mut world, BEN, group);
    assert_all_read(&mut world, new, &[ALICE, BEN, CARA]);
}

/// The phone starts the upgrade and is lost. The tablet, which linked it, goes on.
#[test]
fn the_tablet_takes_over_an_upgrade_from_the_phone_that_was_lost_meanwhile() {
    for (phone, tablet) in [(ALICE, ALICE_TABLET), (ALICE_TABLET, ALICE)] {
        let (mut world, group) = phone_and_tablet(phone, tablet);
        world.offline.push(CARA);
        start(&mut world, phone, group).unwrap();
        world.settle();
        assert_eq!(step(&mut world, BEN, group), Step::Started);

        lose(&mut world, tablet, phone);
        start(&mut world, tablet, group).unwrap();
        world.offline = vec![phone];
        world.settle();
        let new = successor(&mut world, BEN, group);
        assert_eq!(successor(&mut world, CARA, group), new);
        let mut left = vec![tablet, BEN, CARA];
        left.sort_unstable();
        assert_eq!(world.members(CARA, new), left);
    }
}

#[test]
fn a_member_who_heard_that_the_phone_was_lost_does_not_go_back_to_it() {
    for (phone, tablet) in [(ALICE, ALICE_TABLET), (ALICE_TABLET, ALICE)] {
        let (mut world, group) = phone_and_tablet(phone, tablet);
        world.offline.push(CARA);
        start(&mut world, phone, group).unwrap();
        world.settle();
        lose(&mut world, tablet, phone);
        start(&mut world, tablet, group).unwrap();
        world.settle();

        world
            .devices
            .run(phone, |id| ClientCommand::cancel_group_upgrade(id, group))
            .unwrap();
        start(&mut world, phone, group).unwrap();
        world.offline = vec![CARA];
        world.settle();
        world.offline.clear();
        world.settle();
        let new = successor(&mut world, BEN, group);
        assert_eq!(successor(&mut world, CARA, group), new);
        assert_all_read(&mut world, new, &[tablet, BEN, CARA]);
    }
}

/// Ben answered the tablet, and then follows the lost phone, of which he heard
/// nothing. The tablet makes no group that leaves him behind.
#[test]
fn a_member_who_follows_someone_else_since_is_waited_for() {
    let mut waited = 0;
    for (phone, tablet) in [(ALICE, ALICE_TABLET), (ALICE_TABLET, ALICE)] {
        let (mut world, group) = phone_and_tablet(phone, tablet);
        world.offline = vec![CARA, phone];
        start(&mut world, tablet, group).unwrap();
        world.settle();
        lose(&mut world, tablet, phone);
        start(&mut world, phone, group).unwrap();
        world.offline = vec![CARA];
        world.settle();
        world.offline = vec![phone];
        world.settle();
        if step(&mut world, tablet, group) == Step::Started {
            waited += 1;
            assert_eq!(waits_for(&mut world, tablet, group), [BEN, CARA]);
            change(&mut world, tablet, |id| {
                ClientCommand::cancel_group_upgrade(id, group)
            });
            start(&mut world, tablet, group).unwrap();
            world.settle();
        }
        let new = successor(&mut world, BEN, group);
        assert_all_read(&mut world, new, &[tablet, BEN, CARA]);
    }
    assert_eq!(waited, 1);
}

#[test]
fn a_lost_phone_that_was_linked_later_upgrades_nothing_for_those_who_know() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    world.devices.enter(ALICE_TABLET, linkable(ALICE_TABLET));
    world.devices.link(ALICE_TABLET, ALICE, ALICE_TABLET);
    world.devices.befriend(ALICE_TABLET, BEN);
    change(&mut world, ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(ALICE_TABLET))
    });
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN]);
    world.devices.unreachable.insert(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.settle();
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(step(&mut world, ALICE, group), Step::Started);
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
}

/// Cara agreed to be Dan's device and took that back. Dan linked her all the same,
/// and then says that he removed her.
#[test]
fn a_consent_that_was_taken_back_lets_nobody_leave_the_member_out() {
    let (mut world, group) = old_group(&[CARA, DAN]);
    update(&mut world, &[ALICE, CARA, DAN]);
    let consent = world.devices.consent(DAN, CARA, DAN).unwrap();
    change(&mut world, CARA, ClientCommand::withdraw_link_consent);
    world.devices.approve(DAN, CARA, &consent).unwrap();
    world.settle();
    world.devices.unlink(DAN, CARA, &[]).unwrap();
    everyone_writes(&mut world, group, &[ALICE, CARA, DAN]);

    start(&mut world, ALICE, group).unwrap();
    world.settle();
    let new = successor(&mut world, CARA, group);
    assert_all_read(&mut world, new, &[ALICE, CARA, DAN]);
}

/// Dan is Ben's phone here, which is not in the group. It links the tablet after that
/// answered, and only Alice hears of it.
#[test]
fn a_device_that_is_linked_after_it_answered_does_not_hold_up_the_group() {
    let (mut world, group) = old_group(&[BEN, BEN_TABLET, CARA]);
    update(&mut world, &[ALICE, BEN, BEN_TABLET, CARA]);
    world.devices.enter(DAN, linkable(DAN));
    world.devices.befriend(ALICE, DAN);
    world.devices.link(DAN, BEN, DAN);
    everyone_writes(&mut world, group, &[ALICE, BEN, BEN_TABLET, CARA]);
    world.offline = vec![CARA];
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);

    world.offline = vec![CARA, BEN, BEN_TABLET];
    world.devices.link(DAN, BEN_TABLET, DAN);
    world.settle();
    world.offline = vec![BEN, BEN_TABLET];
    world.settle();
    assert_eq!(step(&mut world, ALICE, group), Step::Upgraded);
    world.offline.clear();
    world.settle();
    let new = successor(&mut world, BEN_TABLET, group);
    assert_all_read(&mut world, new, &[ALICE, BEN, BEN_TABLET, CARA]);
}
