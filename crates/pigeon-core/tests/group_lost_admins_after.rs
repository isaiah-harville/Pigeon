// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who comes back to a group whose admins lost every device, who leaves it, and
//! what its members still say.

mod common;

use common::directory::*;
use common::groups::*;
use common::lost_admins::*;
use pigeon_core::wire_proto as proto;
use pigeon_core::{ClientCommand, GroupId};
use prost::Message;
use proto::app_event::Body;

const DAY_MS: i64 = 24 * 3600 * 1000;

fn leave(world: &mut Groups, seed: u8, group: GroupId) {
    world
        .devices
        .run(seed, |id| ClientCommand::leave_group(id, group))
        .unwrap();
}

fn waiting(world: &mut Groups, seed: u8) -> usize {
    common::checkpoint(world.devices.client(seed))
        .waiting_group_welcomes
        .len()
}

/// The directory takes Alice's phone off her list, the others follow, and the old
/// mailbox expires before her phone has read any of it.
fn lose_phone_for_a_month(world: &mut Groups, group: GroupId) {
    let old = mailbox(world, BEN, group);
    world.offline.push(ALICE);
    tell(world, &REST, &signed("alice", 2, &[]));
    sync(world, &REST, 2);
    world.expire(&old);
}

#[test]
fn a_lost_phone_that_is_found_joins_again() {
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &REST, 2);
    let back = signed("alice", 3, &[(ALICE, 3)]);
    tell(&mut world, &[ALICE, BEN, CARA, DAN], &back);
    world.offline.clear();
    sync(&mut world, &[ALICE, BEN, CARA, DAN], 3 + 24 * 3600 * 1000);
    for seed in [ALICE, BEN, CARA, DAN] {
        assert_eq!(
            world.members(seed, group),
            [ALICE, BEN, CARA, DAN],
            "on {seed}"
        );
    }
    rename(&mut world, ALICE, group).unwrap();
    assert_eq!(world.group(DAN, group).unwrap().name, "Runners");
}

#[test]
fn a_member_removed_before_the_admins_were_lost_joins_again() {
    let (mut world, group) = walkers();
    world.meet(("ben", &[BEN]), ("cara", &[CARA]));
    world.devices.publish(&signed("cara", 2, &[]));
    world.sync(2);
    assert_eq!(world.members(CARA, group), [ALICE, BEN, DAN]);
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &[BEN, DAN], 3);
    tell(&mut world, &REST, &signed("cara", 3, &[(CARA, 3)]));
    sync(&mut world, &REST, 4 + 24 * 3600 * 1000);
    for seed in REST {
        assert_eq!(world.members(seed, group), REST, "on {seed}");
    }
}

#[test]
fn a_lost_phone_that_never_read_its_removal_joins_again() {
    let (mut world, group) = walkers();
    lose_phone_for_a_month(&mut world, group);
    let back = signed("alice", 3, &[(ALICE, 3)]);
    tell(&mut world, &[ALICE, BEN, CARA, DAN], &back);
    world.offline.clear();
    sync(&mut world, &[ALICE, BEN, CARA, DAN], 3 + DAY_MS);
    assert_eq!(world.members(ALICE, group), [ALICE, BEN, CARA, DAN]);
    rename(&mut world, ALICE, group).unwrap();
    assert_eq!(world.group(DAN, group).unwrap().name, "Runners");
}

#[test]
fn a_welcome_waits_for_the_list_that_lets_it_in() {
    let (mut world, group) = walkers();
    lose_phone_for_a_month(&mut world, group);
    let back = signed("alice", 3, &[(ALICE, 3)]);
    tell(&mut world, &REST, &back);
    world.offline.clear();
    sync(&mut world, &REST, 3 + DAY_MS);
    assert_eq!(waiting(&mut world, ALICE), 1);
    let wanted = world.devices.events(ALICE);
    assert!(
        wanted
            .iter()
            .any(|event| matches!(event, Body::DeviceListWanted(wanted) if wanted.version == 3))
    );

    world.devices.relaunch(ALICE, Some(pinned()));
    tell(&mut world, &[ALICE], &back);
    assert_eq!(waiting(&mut world, ALICE), 0);
    world.settle();
    rename(&mut world, ALICE, group).unwrap();
    assert_eq!(world.group(DAN, group).unwrap().name, "Runners");
}

#[test]
fn a_member_comes_back_through_a_phone_it_only_knows_from_the_list() {
    let (mut world, group) = walkers();
    world.meet(("ben", &[BEN]), ("cara", &[CARA]));
    world.meet(("ben", &[BEN]), ("dan", &[DAN]));
    world.devices.publish(&signed("cara", 2, &[]));
    world.sync(2);
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &[BEN, DAN], 3);

    world.offline.push(BEN);
    world.devices.join(BEN_NEW, "ben");
    for list in [
        signed("dan", 1, &[(DAN, 1)]),
        signed("cara", 3, &[(CARA, 3)]),
    ] {
        tell(&mut world, &[BEN_NEW], &list);
    }
    world.devices.add(&[BEN_NEW], "dan");
    world.devices.add(&[BEN_NEW], "cara");
    let ben = signed("ben", 2, &[(BEN_NEW, 2)]);
    tell(&mut world, &[DAN, BEN_NEW], &ben);
    sync(&mut world, &[DAN, BEN_NEW], 4 + DAY_MS);
    assert_eq!(world.members(BEN_NEW, group), [BEN_NEW, CARA, DAN]);
    assert_eq!(world.members(CARA, group), [BEN_NEW, CARA, DAN]);
}

#[test]
fn a_message_that_arrives_after_its_sender_was_removed_is_still_shown() {
    let (mut world, group) = walkers();
    replace_phone(&mut world);
    sync(&mut world, &[BEN, CARA, DAN, ALICE_NEW], 2);
    for seed in REST {
        world.devices.events(seed);
    }
    world.offline.push(CARA);
    world.say(CARA, group, "on my way").unwrap();
    world
        .devices
        .run(ALICE_NEW, |id| {
            ClientCommand::remove_group_member(id, group, root(CARA))
        })
        .unwrap();
    world.settle();
    world.offline.retain(|seed| *seed != CARA);
    world.settle();
    assert_eq!(world.members(DAN, group), [ALICE_NEW, BEN, DAN]);
    let texts = world.group_texts(DAN);
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].1, "on my way");
}

#[test]
fn members_who_all_leave_a_group_without_admins_do_not_wait_for_each_other() {
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &REST, 2);
    for seed in REST {
        leave(&mut world, seed, group);
    }
    world.settle();
    let left = REST.map(|seed| world.members(seed, group).contains(&seed));
    assert_eq!(left.iter().filter(|stays| **stays).count(), 1);
}

#[test]
fn members_who_are_leaving_still_replace_the_lost_admin() {
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    for seed in REST {
        leave(&mut world, seed, group);
    }
    world.settle();
    assert_eq!(world.members(BEN, group), [ALICE, BEN, CARA, DAN]);
    tell(&mut world, &REST, &signed("alice", 2, &[]));
    sync(&mut world, &REST, 2);
    let left = REST.map(|seed| world.members(seed, group).contains(&seed));
    assert_eq!(left.iter().filter(|stays| **stays).count(), 1);
}

#[test]
fn a_mailbox_closed_to_this_device_is_given_up_with_one_warning() {
    let (mut world, group) = walkers();
    let old = mailbox(&mut world, BEN, group);
    replace_phone(&mut world);
    sync(&mut world, &REST, 2);
    world.devices.events(BEN);
    let close = |world: &mut Groups| {
        let id = old.clone().try_into().unwrap();
        world
            .devices
            .run(BEN, |step| {
                ClientCommand::close_former_group_mailbox(step, group, id)
            })
            .unwrap();
    };
    close(&mut world);
    close(&mut world);
    assert!(world.group(BEN, group).unwrap().former_mailboxes.is_empty());
    let events = world.devices.events(BEN);
    let is_warning = |event: &&Body| matches!(event, Body::GroupSecurityWarning(warning) if warning.code == 5 && warning.evidence_id == old);
    assert_eq!(events.iter().filter(is_warning).count(), 1);
}

#[test]
fn a_waiting_welcome_asks_for_the_list_of_an_admin_who_has_no_device_back() {
    let (mut world, group) = walkers();
    world.meet(("ben", &[BEN]), ("cara", &[CARA]));
    world.devices.publish(&signed("cara", 2, &[]));
    world.sync(2);
    world.offline.push(ALICE);
    let alice = signed("alice", 2, &[]);
    tell(&mut world, &[BEN, DAN], &alice);
    sync(&mut world, &[BEN, DAN], 3);
    tell(&mut world, &REST, &signed("cara", 3, &[(CARA, 3)]));
    world.devices.events(CARA);
    sync(&mut world, &REST, 4 + DAY_MS);
    assert_eq!(waiting(&mut world, CARA), 1);
    let wanted = world.devices.events(CARA);
    assert!(wanted.iter().any(|event| {
        matches!(event, Body::DeviceListWanted(wanted)
            if wanted.version == 2 && wanted.account.as_ref().unwrap().account == "alice")
    }));
    tell(&mut world, &[CARA], &alice);
    assert_eq!(world.members(CARA, group), REST);
}

#[test]
fn one_list_that_lets_in_two_welcomes_raises_an_event_for_each() {
    let (mut world, first) = walkers();
    let second = world.create(ALICE, &REST);
    world.sync(1);
    lose_phone_for_a_month(&mut world, first);
    let back = signed("alice", 3, &[(ALICE, 3)]);
    tell(&mut world, &REST, &back);
    world.offline.clear();
    let old = mailbox(&mut world, ALICE, second);
    world.expire(&old);
    sync(&mut world, &REST, 3 + DAY_MS);
    assert_eq!(waiting(&mut world, ALICE), 2);
    let joined = world.devices.give(ALICE, &back).unwrap();
    let ids: std::collections::BTreeSet<_> = joined
        .events
        .iter()
        .map(|event| proto::AppEvent::decode(event.encode().as_slice()).unwrap())
        .filter(|event| matches!(event.body, Some(Body::GroupCreated(_))))
        .map(|event| event.event_id)
        .collect();
    assert_eq!(ids.len(), 2);
}

#[test]
fn a_removed_device_is_not_heard_after_its_mailbox_is_forgotten() {
    let (mut world, group) = walkers();
    let old = mailbox(&mut world, BEN, group);
    replace_phone(&mut world);
    sync(&mut world, &REST, 2);
    let said = world.say(ALICE, group, "it is me").unwrap();
    let item = proto::OutboundItem::decode(said.outbound[0].encode().as_slice()).unwrap();
    let payload = item.payload;
    world.devices.events(BEN);
    let read = |id: String| {
        let body = proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
            kind: proto::OutboundKind::GroupMessage as i32,
            payload,
            request_id: id.clone(),
            now_ms: 40 * DAY_MS,
            former_mailbox: old,
        });
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id: id,
            body: Some(body),
        };
        ClientCommand::decode(&command.encode_to_vec())
    };
    world.devices.run(BEN, read).unwrap();
    assert!(world.group(BEN, group).unwrap().former_mailboxes.is_empty());
    assert!(world.group_texts(BEN).is_empty());
}

#[test]
fn a_leave_ends_when_the_admins_account_closes_before_their_next_phone_joins() {
    let (mut world, group) = walkers();
    world.offline.push(ALICE);
    tell(&mut world, &REST, &signed("alice", 2, &[(ALICE_NEW, 2)]));
    sync(&mut world, &REST, 2);
    for seed in REST {
        leave(&mut world, seed, group);
    }
    world.settle();
    let last = REST
        .into_iter()
        .find(|seed| world.members(*seed, group) == [*seed])
        .unwrap();
    assert!(world.group(last, group).unwrap().local_leave_pending);
    tell(&mut world, &[last], &signed("alice", 3, &[]));
    assert!(!world.group(last, group).unwrap().local_leave_pending);
}
