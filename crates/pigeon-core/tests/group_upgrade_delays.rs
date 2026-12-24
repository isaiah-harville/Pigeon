// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Upgrading a group (ADR 0024) while someone is offline, locked, or late.

mod common;

use common::chat::*;
use common::groups::*;
use common::linked::*;
use common::upgrades::*;
use pigeon_core::ClientCommand;
use pigeon_core::wire_proto::GroupUpgradeStep as Step;

#[test]
fn a_member_who_was_offline_comes_along_though_the_upgrader_was_removed_since() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN, CARA]);
    add_tablet(&mut world, group);
    everyone_writes(&mut world, group, &[ALICE, ALICE_TABLET, BEN, CARA]);
    world.devices.register(ALICE_TABLET, CARA);
    world.offline.push(BEN);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    world.offline = vec![CARA];
    world.settle();
    let new = successor(&mut world, BEN, group);
    assert_eq!(step(&mut world, CARA, group), Step::Started);

    world.devices.unlink(ALICE_TABLET, ALICE, &[]).unwrap();
    world.settle();
    world.offline = vec![ALICE];
    world.settle();
    assert_eq!(successor(&mut world, CARA, group), new);
    let left = [ALICE_TABLET, BEN, CARA];
    world.sync(2);
    assert_eq!(world.members(CARA, new), left);
    assert_all_read(&mut world, new, &left);
}

#[test]
fn another_admin_adds_someone_to_the_new_group_again() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.befriend(BEN, CARA);
    change(&mut world, ALICE, |id| {
        ClientCommand::promote_group_admin(id, group, root(BEN))
    });
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    let new = successor(&mut world, CARA, group);
    change(&mut world, ALICE, |id| {
        ClientCommand::remove_group_member(id, new, root(CARA))
    });
    assert_eq!(world.members(BEN, new), [ALICE, BEN]);
    change(&mut world, BEN, |id| {
        ClientCommand::add_group_member(id, new, root(CARA))
    });
    assert_eq!(successor(&mut world, CARA, group), new);
    assert_all_read(&mut world, new, &[ALICE, BEN, CARA]);
}

/// Cara heard that the group was replaced, and never got her Welcome. Ben adds her
/// again. Returns whether she is in.
fn ben_adds_cara_whose_welcome_was_lost(is_old_admin: bool) -> bool {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.befriend(BEN, CARA);
    let promote = |world: &mut Groups, group| {
        change(world, ALICE, |id| {
            ClientCommand::promote_group_admin(id, group, root(BEN))
        });
    };
    if is_old_admin {
        promote(&mut world, group);
    }
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    start(&mut world, ALICE, group).unwrap();
    for offline in [vec![CARA], vec![ALICE, BEN], vec![CARA]] {
        world.offline = offline;
        world.settle();
    }
    world.lose_welcomes();
    world.offline.clear();
    world.settle();
    assert_eq!(step(&mut world, CARA, group), Step::Upgraded);
    assert_eq!(common::snapshot(world.devices.client(CARA)).groups.len(), 1);

    let new = successor(&mut world, BEN, group);
    if !is_old_admin {
        promote(&mut world, new);
    }
    world.offline = vec![ALICE];
    for change_member in [
        ClientCommand::remove_group_member,
        ClientCommand::add_group_member,
    ] {
        change(&mut world, BEN, |id| change_member(id, new, root(CARA)));
    }
    if world.group(CARA, new).is_none() {
        return false;
    }
    assert_eq!(successor(&mut world, CARA, group), new);
    assert_all_read(&mut world, new, &[BEN, CARA]);
    true
}

#[test]
fn an_admin_of_the_old_group_adds_someone_whose_welcome_was_lost() {
    assert!(ben_adds_cara_whose_welcome_was_lost(true));
}

#[test]
fn someone_who_was_no_admin_of_the_old_group_cannot_pass_a_group_off_as_the_new_one() {
    assert!(!ben_adds_cara_whose_welcome_was_lost(false));
}

#[test]
fn a_member_who_links_a_device_after_answering_answers_again() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline.push(CARA);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);

    world.devices.enter(BEN_TABLET, linkable(BEN_TABLET));
    world.devices.link(BEN, BEN_TABLET, BEN);
    world.devices.befriend(ALICE, BEN_TABLET);
    change(&mut world, ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(BEN_TABLET))
    });
    everyone_writes(&mut world, group, &[BEN_TABLET]);
    world.offline.clear();
    world.settle();
    let new = successor(&mut world, BEN, group);
    let persons = world.group(CARA, new).unwrap().persons;
    assert_eq!(persons.len(), 3);
    assert_all_read(&mut world, new, &[ALICE, BEN, BEN_TABLET, CARA]);
}

#[test]
fn someone_who_was_out_while_the_owners_phone_was_locked_answers_again() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    world.devices.befriend(BEN, CARA);
    change(&mut world, ALICE, |id| {
        ClientCommand::promote_group_admin(id, group, root(BEN))
    });
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    world.offline = vec![BEN, CARA];
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    world.devices.relaunch_locked(ALICE);
    world.offline.clear();
    world.settle();
    assert_eq!(step(&mut world, ALICE, group), Step::Started);
    for change_member in [
        ClientCommand::remove_group_member,
        ClientCommand::add_group_member,
    ] {
        change(&mut world, BEN, |id| change_member(id, group, root(CARA)));
    }
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);
    update(&mut world, &[ALICE]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    let new = successor(&mut world, CARA, group);
    assert_all_read(&mut world, new, &[ALICE, BEN, CARA]);
}

#[test]
fn an_offer_read_late_says_nothing_of_who_was_added_since() {
    let (mut world, group) = old_group(&[BEN]);
    world.devices.enter(DAN, client(DAN));
    world.devices.befriend(ALICE, DAN);
    update(&mut world, &[ALICE, BEN]);
    everyone_writes(&mut world, group, &[ALICE, BEN]);
    world.offline.push(BEN);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    change(&mut world, ALICE, |id| {
        ClientCommand::add_group_member(id, group, root(DAN))
    });
    let coordination_id = world.group(ALICE, group).unwrap().coordination_id;
    world.swap_last(&coordination_id);
    world.offline.clear();
    world.settle();
    let state = common::checkpoint(world.devices.client(BEN));
    let known = &state.groups[0];
    assert!(known.upgrade.is_some());
    let reads = |seed| {
        known
            .reading_member_ids
            .contains(&member(seed).as_bytes().to_vec())
    };
    assert!(reads(ALICE) && !reads(DAN));
    assert_eq!(waits_for(&mut world, ALICE, group), [BEN, DAN]);
}

#[test]
fn phones_that_are_locked_keep_what_they_have_to_do_for_the_upgrade() {
    let (mut world, group) = old_group(&[BEN]);
    update(&mut world, &[ALICE, BEN]);
    everyone_writes(&mut world, group, &[ALICE, BEN]);
    world.offline.push(BEN);
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    world.offline.clear();
    world.devices.relaunch_locked(BEN);
    world.settle();
    assert_eq!(step(&mut world, BEN, group), Step::Started);
    assert_eq!(waits_for(&mut world, ALICE, group), [BEN]);

    world.devices.relaunch_locked(ALICE);
    update(&mut world, &[BEN]);
    everyone_writes(&mut world, group, &[BEN]);
    assert!(waits_for(&mut world, ALICE, group).is_empty());
    assert_eq!(step(&mut world, BEN, group), Step::Started);
    assert_nothing_refused(&world);

    update(&mut world, &[ALICE]);
    everyone_writes(&mut world, group, &[BEN]);
    let new = successor(&mut world, BEN, group);
    assert_all_read(&mut world, new, &[ALICE, BEN]);
}

#[test]
fn someone_who_blocked_the_owner_is_not_upgraded_and_keeps_the_group_where_it_is() {
    let (mut world, group) = old_group(&[BEN, CARA]);
    update(&mut world, &[ALICE, BEN, CARA]);
    everyone_writes(&mut world, group, &[ALICE, BEN, CARA]);
    change(&mut world, CARA, |id| {
        ClientCommand::block_pairwise_contact(id, member(ALICE))
    });
    start(&mut world, ALICE, group).unwrap();
    world.settle();
    assert_eq!(waits_for(&mut world, ALICE, group), [CARA]);
    assert_eq!(common::snapshot(world.devices.client(CARA)).groups.len(), 1);
}
