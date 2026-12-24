// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Replacing a group of devices with a group of linked people (ADR 0024).

mod common;

use common::chat::*;
use common::groups::*;
use common::linked::*;
use common::upgrades::*;
use pigeon_core::ClientCommand;
use pigeon_core::wire_proto::GroupUpgradeStep as Step;

#[test]
fn a_group_upgrades_once_every_client_can_follow_and_the_owner_agrees() {
    let (mut world, group) = old_group(&[BEN, CARA, DAN]);
    change(&mut world, ALICE, |id| {
        ClientCommand::promote_group_admin(id, group, root(BEN))
    });
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[BEN, CARA, DAN]);
    assert_eq!(step(&mut world, ALICE, group), Step::Ready);
    assert_eq!(waits_for(&mut world, ALICE, group), [DAN]);

    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(step(&mut world, ALICE, group), Step::Started);
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
    assert_all_read(&mut world, group, &[ALICE, BEN, CARA, DAN]);

    update(&mut world, &[DAN]);
    everyone_writes(&mut world, group, &[DAN]);
    assert_nothing_refused(&world);
    let all = [ALICE, BEN, CARA, DAN];
    let new = successor(&mut world, ALICE, group);
    for seed in all {
        assert_eq!(successor(&mut world, seed, group), new);
        assert_eq!(world.members(seed, new), all, "on {seed}");
        let state = world.group(seed, new).unwrap();
        assert_eq!((state.name.as_str(), state.persons.len()), ("Walkers", 4));
        assert!(state.admin_identities.contains(&root(BEN).to_vec()));
        assert!(!state.admin_identities.contains(&root(CARA).to_vec()));
        assert_eq!(state.owner_identity, root(ALICE));
        assert!(world.say(seed, group, "too late").is_err());
    }
    assert_all_read(&mut world, new, &all);
}

#[test]
fn an_owner_can_start_as_soon_as_their_client_reads_linked_devices() {
    let (mut world, group) = old_group(&[BEN]);
    assert_eq!(step(&mut world, ALICE, group), Step::NotAllowed);
    world.devices.client(ALICE).read_linked_devices();
    assert_eq!(step(&mut world, ALICE, group), Step::Ready);
}

#[test]
fn a_released_client_meets_nothing_it_cannot_read_and_keeps_its_group() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    assert_nothing_refused(&world);
    for seed in [ALICE, BEN, CARA] {
        let groups = common::snapshot(world.devices.client(seed)).groups;
        assert_eq!(groups.len(), 1, "on {seed}");
    }
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);

    change(&mut world, ALICE, |id| {
        ClientCommand::remove_group_member(id, group, root(CARA))
    });
    let new = successor(&mut world, BEN, group);
    assert_eq!(world.members(BEN, new), [ALICE, BEN]);
}

#[test]
fn only_the_owner_can_start_a_upgrade() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    change(&mut world, ALICE, |id| {
        ClientCommand::promote_group_admin(id, group, root(BEN))
    });
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
    assert!(start(&mut world, BEN, group).is_err());
}

#[test]
fn two_linked_devices_become_one_person_who_owns_the_new_group() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    add_tablet(&mut world, group);
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN]);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    let new = successor(&mut world, BEN, group);
    let persons = world.group(BEN, new).unwrap().persons;
    assert_eq!(persons.len(), 2);
    let owner = persons.iter().find(|person| person.is_owner).unwrap();
    assert_eq!(owner.device_identities.len(), 2);
    assert_all_read(&mut world, new, &[ALICE, ALICE_TABLET, BEN]);
}

#[test]
fn the_tablet_upgrades_the_group_after_the_phone_that_owned_it_is_lost() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN, CARA]);
    add_tablet(&mut world, group);
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN, CARA]);
    lose(&mut world, ALICE_TABLET, ALICE);
    start(&mut world, ALICE_TABLET, group).unwrap();
    world.settle();
    let left = [ALICE_TABLET, BEN, CARA];
    let new = successor(&mut world, CARA, group);
    assert_eq!(world.members(CARA, new), left);
    assert_all_read(&mut world, new, &left);

    world.offline.clear();
    world.settle();
    assert_eq!(
        common::snapshot(world.devices.client(ALICE)).groups.len(),
        1
    );
    assert_eq!(world.members(CARA, new), left);
}

#[test]
fn the_first_device_upgrades_a_group_that_a_lost_device_linked_later_owned() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    world.devices.enter(ALICE_TABLET, linkable(ALICE_TABLET));
    world.devices.link(ALICE_TABLET, ALICE, ALICE_TABLET);
    for add in [
        ClientCommand::add_group_member,
        ClientCommand::promote_group_admin,
    ] {
        change(&mut world, ALICE, |id| add(id, group, root(ALICE_TABLET)));
    }
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN]);
    lose(&mut world, ALICE_TABLET, ALICE);
    assert_eq!(step(&mut world, ALICE_TABLET, group), Step::Ready);
    start(&mut world, ALICE_TABLET, group).unwrap();
    world.settle();
    let new = successor(&mut world, BEN, group);
    assert_eq!(world.members(BEN, new), [ALICE_TABLET, BEN]);
}

#[test]
fn a_lost_phone_cannot_upgrade_the_group_it_owned() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    add_tablet(&mut world, group);
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN]);
    world.devices.register(ALICE_TABLET, BEN);
    world.settle();
    world.devices.unreachable.insert(ALICE);
    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.settle();
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(step(&mut world, ALICE, group), Step::Started);
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
    assert_eq!(step(&mut world, ALICE_TABLET, group), Step::Ready);
}

#[test]
fn of_two_upgrades_at_the_same_time_one_goes_on() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    add_tablet(&mut world, group);
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN]);
    start(&mut world, ALICE, group).unwrap();
    start(&mut world, ALICE_TABLET, group).unwrap();
    world.settle();
    let new = successor(&mut world, BEN, group);
    for seed in [ALICE, ALICE_TABLET] {
        assert_eq!(successor(&mut world, seed, group), new);
    }
    assert_all_read(&mut world, new, &[ALICE, ALICE_TABLET, BEN]);
}

#[test]
fn a_cancelled_upgrade_leaves_the_group_as_it_was_and_can_start_again() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline.push(CARA);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(step(&mut world, BEN, group), Step::Started);
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);
    change(&mut world, ALICE, |id| {
        ClientCommand::cancel_group_upgrade(id, group)
    });
    world.offline.clear();
    world.settle();
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
    assert_eq!(step(&mut world, ALICE, group), Step::Ready);
    assert_all_read(&mut world, group, &[ALICE, BEN, CARA]);

    start(&mut world, ALICE, group).unwrap();
    world.settle();
    successor(&mut world, CARA, group);
}

#[test]
fn a_upgrade_survives_restarts_and_takes_someone_who_was_added_meanwhile() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.enter(DAN, linkable(DAN));
    world.devices.befriend(ALICE, DAN);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline.push(CARA);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    change(&mut world, ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(DAN))
    });
    everyone_writes(&mut world, group, &[DAN]);
    update(&mut world, &[ALICE, BEN, DAN]);
    world.offline.clear();
    world.settle();
    let new = successor(&mut world, DAN, group);
    let all = [ALICE, BEN, CARA, DAN];
    assert_eq!(world.members(DAN, new), all);
    update(&mut world, &all);
    assert_all_read(&mut world, new, &all);
}

#[test]
fn a_released_client_that_joins_during_a_upgrade_meets_nothing_it_cannot_read() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.enter(DAN, client(DAN));
    world.devices.befriend(ALICE, DAN);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline.push(CARA);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    change(&mut world, ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(DAN))
    });
    world.offline.clear();
    world.settle();
    assert_eq!(world.members(DAN, group), [ALICE, BEN, CARA, DAN]);
    change(&mut world, ALICE, |id| {
        ClientCommand::cancel_group_upgrade(id, group)
    });
    assert_all_read(&mut world, group, &[ALICE, BEN, CARA, DAN]);
    assert_nothing_refused(&world);

    update(&mut world, &[DAN]);
    everyone_writes(&mut world, group, &[DAN]);
    assert_eq!(step(&mut world, BEN, group), Step::NotAllowed);
    assert_eq!(step(&mut world, ALICE, group), Step::Ready);
}
