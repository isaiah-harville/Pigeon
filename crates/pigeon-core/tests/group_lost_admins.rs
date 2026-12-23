// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group whose admins have lost every device goes on: its members take those
//! devices out, move to a mailbox they have no part in, and let the next ones in.

mod common;

use common::directory::*;
use common::groups::*;
use common::lost_admins::*;
use common::snapshot;
use pigeon_core::wire_proto as proto;
use pigeon_core::{ClientCommand, PinnedDirectory, SigningKeypair};
use proto::GroupPolicyChangeKind as Kind;
use proto::app_event::Body;

#[test]
fn the_only_admins_next_phone_joins_and_is_the_admin() {
    let (mut world, group) = walkers();
    let old = mailbox(&mut world, BEN, group);
    replace_phone(&mut world);
    sync(&mut world, &[BEN, CARA, DAN, ALICE_NEW], 2);

    let next = mailbox(&mut world, BEN, group);
    assert_ne!(next, old);
    for seed in [ALICE_NEW, BEN, CARA, DAN] {
        assert_eq!(world.members(seed, group), [ALICE_NEW, BEN, CARA, DAN]);
        assert_eq!(mailbox(&mut world, seed, group), next);
        let admins = world.group(seed, group).unwrap().admin_identities;
        assert_eq!(admins, [root(ALICE_NEW).to_vec()]);
    }
    for seed in REST {
        let notices = world.device_notices(seed);
        let expected = [
            (Kind::DevicesChanged, ALICE, true),
            (Kind::DevicesChanged, ALICE_NEW, false),
        ];
        assert_eq!(notices, expected, "on {seed}");
    }
    world.say(ALICE_NEW, group, "new phone").unwrap();
    world.settle();
    for seed in REST {
        assert_eq!(world.group_texts(seed), [from("alice", "new phone")]);
    }
    assert!(rename(&mut world, BEN, group).is_err());
    rename(&mut world, ALICE_NEW, group).unwrap();
    assert_eq!(world.group(DAN, group).unwrap().name, "Runners");
}

#[test]
fn every_member_controls_the_new_mailbox_until_an_admin_device_is_in() {
    let (mut world, group) = walkers();
    replace_phone(&mut world);
    let before = world.registrations.len();
    world.sync_on(BEN, 2);
    world.settle();

    let next = mailbox(&mut world, BEN, group);
    let [registration] = &world.registrations[before..].to_vec()[..] else {
        panic!("one registration")
    };
    assert_eq!(registration.coordination_id, next);
    assert_eq!(registration.capabilities.len(), 4);
    assert!(registration.capabilities.iter().all(|one| one.can_control));
    let is_known = |key: &Vec<u8>| {
        registration
            .capabilities
            .iter()
            .any(|one| one.public_key == *key)
    };
    let lost = world.group(ALICE, group).unwrap().capability_public_key;
    assert!(!is_known(&lost));

    world.sync_on(CARA, 3);
    world.settle();
    let control = control_after(&mut world, &[BEN, CARA, DAN, ALICE_NEW], 4);
    let controls = control.capabilities.iter().filter(|one| one.can_control);
    assert_eq!(control.coordination_id, next);
    assert_eq!(controls.count(), 2, "the admin's, and the key nobody has");
}

/// The last capability set a member gives the relay while the group catches up.
fn control_after(world: &mut Groups, seeds: &[u8], now_ms: i64) -> proto::GroupRelayControl {
    sync(world, seeds, now_ms);
    world.controls.last().unwrap().clone()
}

#[test]
fn a_group_whose_admin_closed_the_account_makes_nobody_an_admin() {
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &REST, 2);
    for seed in REST {
        let state = world.group(seed, group).unwrap();
        assert_eq!(world.members(seed, group), REST);
        assert!(state.admin_identities.is_empty());
        assert!(world.person(seed, group, "alice").is_admin);
        assert!(!world.person(seed, group, "ben").is_admin);
        assert!(rename(&mut world, seed, group).is_err());
        let removed = world.devices.run(seed, |id| {
            ClientCommand::remove_group_member(id, group, root(REST[0]))
        });
        assert!(removed.is_err());
        world.devices.events(seed);
    }
    world.say(BEN, group, "still here").unwrap();
    world.settle();
    assert_eq!(world.group_texts(CARA), [from("ben", "still here")]);

    world
        .devices
        .run(DAN, |id| ClientCommand::leave_group(id, group))
        .unwrap();
    world.settle();
    assert_eq!(world.members(BEN, group), [BEN, CARA]);
    assert_eq!(world.members(CARA, group), [BEN, CARA]);
}

#[test]
fn two_admins_who_both_lost_everything_are_replaced_together() {
    let (mut world, group) = walkers();
    world
        .devices
        .run(ALICE, |id| {
            ClientCommand::promote_group_admin(id, group, root(BEN))
        })
        .unwrap();
    world.settle();
    world.offline.extend([ALICE, BEN]);
    tell(
        &mut world,
        &[CARA, DAN],
        &signed("alice", 2, &[(ALICE_NEW, 2)]),
    );
    sync(&mut world, &[CARA, DAN], 2);
    assert_eq!(world.members(CARA, group), [ALICE, BEN, CARA, DAN]);

    tell(&mut world, &[CARA, DAN], &signed("ben", 2, &[(BEN_NEW, 2)]));
    sync(&mut world, &[CARA, DAN], 3);
    for seed in [CARA, DAN] {
        assert_eq!(world.members(seed, group), [CARA, DAN]);
        assert!(world.person(seed, group, "ben").is_admin);
    }
    let gone: Vec<_> = world
        .devices
        .events(CARA)
        .into_iter()
        .filter_map(|event| {
            let Body::GroupPolicyChanged(change) = event else {
                return None;
            };
            (change.kind() == Kind::DevicesChanged)
                .then_some((change.subject_identity, change.person_id))
        })
        .collect();
    let mut expected = vec![
        (
            root(ALICE).to_vec(),
            common::devices::person("alice").to_bytes(),
        ),
        (
            root(BEN).to_vec(),
            common::devices::person("ben").to_bytes(),
        ),
    ];
    expected.sort();
    assert_eq!(gone, expected);
}

#[test]
fn what_was_sent_to_the_old_mailbox_still_arrives() {
    let (mut world, group) = walkers();
    world.offline.push(CARA);
    world.say(BEN, group, "before the move").unwrap();
    world.settle();
    world.say(CARA, group, "written offline").unwrap();
    replace_phone(&mut world);
    sync(&mut world, &[BEN, DAN], 2);
    assert_ne!(
        mailbox(&mut world, BEN, group),
        mailbox(&mut world, CARA, group)
    );
    world.offline.retain(|seed| *seed != CARA);
    sync(&mut world, &[BEN, CARA, DAN, ALICE_NEW], 3);
    assert_eq!(
        world.group_texts(CARA),
        [
            from("cara", "written offline"),
            from("ben", "before the move")
        ]
    );
    assert_eq!(
        world.group_texts(DAN),
        [
            from("ben", "before the move"),
            from("cara", "written offline")
        ]
    );
    assert_eq!(world.members(CARA, group), [ALICE_NEW, BEN, CARA, DAN]);
}

#[test]
fn an_offline_members_message_moves_with_the_group() {
    let (mut world, group) = walkers();
    world.slow.push(CARA);
    replace_phone(&mut world);
    sync(&mut world, &[BEN, DAN], 2);
    let next = mailbox(&mut world, BEN, group);
    world.say(CARA, group, "after the move").unwrap();
    let pending = snapshot(world.devices.client(CARA)).pending_outbound;
    assert_eq!(pending.last().unwrap().destination, next);
}

#[test]
fn nobody_follows_the_lost_phone_after_it_is_out() {
    let (mut world, group) = walkers();
    replace_phone(&mut world);
    sync(&mut world, &REST, 2);
    let name = world.group(BEN, group).unwrap().name;
    // It has not read the change, and the old mailbox still takes what it sends.
    world
        .devices
        .run(ALICE, |id| ClientCommand::rename_group(id, group, "Mine"))
        .unwrap();
    world.say(ALICE, group, "it is me").unwrap();
    for seed in REST {
        world.devices.events(seed);
    }
    world.offline.retain(|seed| *seed != ALICE);
    world.settle();
    for seed in REST {
        assert_eq!(world.group(seed, group).unwrap().name, name);
        let events = world.devices.events(seed);
        let is_warning = |event: &&Body| matches!(event, Body::GroupSecurityWarning(warning) if warning.code == 4);
        assert_eq!(events.iter().filter(is_warning).count(), 1, "on {seed}");
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Body::GroupMessageReceived(_)))
        );
    }
    assert!(!world.members(ALICE, group).contains(&ALICE));
}

#[test]
fn a_change_the_lost_phone_got_in_first_stands() {
    let (mut world, group) = walkers();
    replace_phone(&mut world);
    world.slow.push(BEN);
    world.sync_on(BEN, 2);
    world.settle();
    world.offline.clear();
    world
        .devices
        .run(ALICE, |id| ClientCommand::rename_group(id, group, "Mine"))
        .unwrap();
    world.settle();
    world.offline.push(ALICE);
    world.slow.clear();
    sync(&mut world, &[BEN, CARA, DAN, ALICE_NEW], 3);
    for seed in [ALICE_NEW, BEN, CARA, DAN] {
        assert_eq!(world.group(seed, group).unwrap().name, "Mine");
        assert_eq!(world.members(seed, group), [ALICE_NEW, BEN, CARA, DAN]);
    }
}

#[test]
fn a_member_restarted_at_any_step_finishes_the_move() {
    let (mut world, group) = walkers();
    let old = mailbox(&mut world, BEN, group);
    replace_phone(&mut world);
    world.slow.push(BEN);
    world.sync_on(BEN, 2);
    world.settle();
    let waiting = |world: &mut Groups| {
        let pending = snapshot(world.devices.client(BEN)).pending_outbound;
        pending
            .iter()
            .map(|item| (item.kind(), item.destination.clone()))
            .collect::<Vec<_>>()
    };
    let queued = waiting(&mut world);
    assert_eq!(queued.len(), 1, "the commit waits for the registration");
    assert_eq!(queued[0].0, proto::OutboundKind::GroupRelayRegistration);
    world.devices.relaunch(BEN, Some(pinned()));
    assert_eq!(waiting(&mut world), queued);

    let id = snapshot(world.devices.client(BEN)).pending_outbound[0]
        .item_id
        .clone();
    world
        .devices
        .run(BEN, |step| {
            ClientCommand::acknowledge_effects(step, vec![id], vec![])
        })
        .unwrap();
    world.devices.relaunch(BEN, Some(pinned()));
    assert_eq!(
        waiting(&mut world),
        [(proto::OutboundKind::GroupCoordinator, old)]
    );
    world.slow.clear();
    world.settle();
    for seed in REST {
        assert_eq!(world.members(seed, group), REST);
        assert_eq!(mailbox(&mut world, seed, group), queued[0].1);
    }
}

#[test]
fn a_member_who_cannot_check_the_list_holds_until_the_key_is_pinned() {
    let next = SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED);
    let both =
        PinnedDirectory::new(DIRECTORY, vec![key().public_key(), next.public_key()]).unwrap();
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    for seed in [BEN, DAN] {
        world.devices.relaunch(seed, Some(both.clone()));
    }
    let list = list("alice", 2, &[(ALICE_NEW, 2)]).sign(&next).encode();
    tell(&mut world, &[BEN, DAN], &list);
    sync(&mut world, &REST, 2);
    assert_eq!(world.members(BEN, group), REST);
    assert!(world.group(CARA, group).unwrap().held_commit.is_some());
    assert_eq!(world.members(CARA, group), [ALICE, BEN, CARA, DAN]);

    world.say(BEN, group, "moved").unwrap();
    world.settle();
    world.devices.relaunch(CARA, Some(both));
    world.settle();
    assert_eq!(world.members(CARA, group), REST);
    assert_eq!(world.group_texts(CARA), [from("ben", "moved")]);
}

#[test]
fn the_last_two_people_go_on_after_the_admin_changes_phone() {
    let alice: (&str, &[u8]) = ("alice", &[ALICE]);
    let ben: (&str, &[u8]) = ("ben", &[BEN]);
    let mut world = Groups::of(&[alice, ben]);
    world.meet(alice, ben);
    let group = world.create(ALICE, &[BEN]);
    world.offline.push(ALICE);
    world.devices.join(ALICE_NEW, "alice");
    tell(&mut world, &[ALICE_NEW], &signed("ben", 1, &[(BEN, 1)]));
    world.devices.add(&[ALICE_NEW], "ben");
    tell(
        &mut world,
        &[BEN, ALICE_NEW],
        &signed("alice", 2, &[(ALICE_NEW, 2)]),
    );
    sync(&mut world, &[BEN, ALICE_NEW], 2);
    assert_eq!(world.members(BEN, group), [ALICE_NEW, BEN]);
    assert_eq!(world.members(ALICE_NEW, group), [ALICE_NEW, BEN]);
}
