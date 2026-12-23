// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group whose members are people with several devices.

use std::time::Duration;

use super::devices::*;
use super::group_world::GroupWorld;
use super::*;
use crate::change::{Original, check};
use crate::client::group_devices::{MAX_GROUP_DEVICES, has_room};
use crate::event::{GroupChange, GroupDeviceChange, MemberRef, PersonEvent};

const PHONE: usize = 0;
const LAPTOP: usize = 1;
const BOB: usize = 2;
const TABLET: usize = 3;

fn birds() -> (GroupWorld, String) {
    let mut world = GroupWorld::of(&["alice", "alice", "bob", "bob"]);
    let group = world.found(PHONE, &[BOB]);
    world.devices.forget_events();
    (world, group)
}

/// What `device` is handed while everyone's connections run.
fn told(world: &mut GroupWorld, device: usize) -> Vec<EventBody> {
    world.settle();
    world.devices.events(device)
}

fn by(world: &GroupWorld, device: usize, name: &str, is_me: bool) -> MemberRef {
    MemberRef {
        member_id: world.devices.id(device),
        person_id: Some(conversation(name)),
        is_me,
    }
}

#[test]
fn everyones_other_devices_join_a_group_made_by_one_device_each() {
    let (mut world, _) = birds();
    for device in 0..4 {
        assert_eq!(
            world.members(device),
            [PHONE, LAPTOP, BOB, TABLET],
            "{device}"
        );
        let group = world.group(device).unwrap();
        assert_eq!(group.persons.len(), 2);
        assert!(group.persons.iter().all(|person| person.is_confirmed
            && person.missing.is_empty()
            && person.devices.len() == 2));
        assert_eq!(group.held, None);
    }
}

#[test]
fn a_member_who_is_added_is_named_as_a_person_and_a_role_covers_both_devices() {
    let mut world = GroupWorld::of(&["alice", "bob", "carol", "carol"]);
    let group = world.found(0, &[1]);
    let carol = world.devices.id(2);
    let alice = world.devices.at(0);
    let mut contacts = alice.contacts().iter();
    let contact = contacts.find(|contact| contact.member_id == carol).unwrap();
    let contact = contact.clone();
    alice.add_group_member(&group, &contact).unwrap();
    world.settle();
    world
        .devices
        .at(0)
        .promote_group_admin(&group, &carol)
        .unwrap();
    let changes: Vec<_> = told(&mut world, 1)
        .into_iter()
        .filter_map(|body| match body {
            EventBody::GroupChanged {
                person_id, change, ..
            } => Some((person_id.unwrap(), change)),
            _ => None,
        })
        .collect();
    let member = carol.clone();
    assert_eq!(
        changes[0],
        (conversation("carol"), GroupChange::MemberAdded { member })
    );
    assert!(
        changes[1..]
            .iter()
            .all(|(person, change)| *person == conversation("carol")
                && matches!(change, GroupChange::AdminPromoted { .. }))
    );
    assert!(changes.len() > 1);
    assert_eq!(world.group(1).unwrap().admins.len(), 3);
}

#[test]
fn what_one_device_does_in_a_group_is_this_users_own_on_the_others() {
    let (mut world, group) = birds();
    let id = world
        .devices
        .at(PHONE)
        .send_group_text(&group, "from the phone")
        .unwrap();
    world.settle();
    let message = |from| move |body: &EventBody| matches!(body, EventBody::GroupMessage { from: sender, text, .. } if *sender == from && text == "from the phone");
    let (own, others) = (
        by(&world, PHONE, "alice", true),
        by(&world, PHONE, "alice", false),
    );
    assert!(world.devices.events(LAPTOP).iter().any(message(own)));
    for device in [BOB, TABLET] {
        assert!(
            world
                .devices
                .events(device)
                .iter()
                .any(message(others.clone()))
        );
    }

    let laptop = world.devices.at(LAPTOP);
    laptop
        .edit_group_text(&group, &id, "from the laptop", None)
        .unwrap();
    let edited = told(&mut world, BOB)
        .into_iter()
        .find_map(|body| match body {
            EventBody::GroupMessageEdited {
                from, message_id, ..
            } => Some((from, message_id)),
            _ => None,
        });
    let (from, target) = edited.unwrap();
    assert_eq!((&from, &target), (&by(&world, LAPTOP, "alice", false), &id));
    let original = Original {
        sender: others.author(),
        recorded_at_ms: 1_000,
        deleted: false,
        has_attachments: false,
    };
    let edit = pigeon_core::MessageChange::Edit { empty_text: false };
    assert_eq!(check(edit, original, from.author(), 2_000), Ok(()));
}

#[test]
fn a_message_read_on_one_device_is_read_on_the_users_others_and_shown_to_its_sender() {
    let (mut world, group) = birds();
    let phone = world.devices.id(PHONE);
    let id = world
        .devices
        .at(PHONE)
        .send_group_text(&group, "hi")
        .unwrap();
    world.settle();
    let read = [(phone, id.clone())];
    world
        .devices
        .at(BOB)
        .mark_group_read(&group, &read)
        .unwrap();
    world.devices.forget_events();
    world.settle();
    for (device, is_me) in [(PHONE, false), (LAPTOP, false), (TABLET, true)] {
        let expected = EventBody::GroupRead {
            group_id: group.clone(),
            by: by(&world, BOB, "bob", is_me),
            message_ids: vec![id.clone()],
        };
        assert!(world.devices.events(device).contains(&expected), "{device}");
    }
}

#[test]
fn a_phone_that_is_replaced_leaves_the_group_and_the_new_one_joins_unasked() {
    let (mut world, group) = birds();
    let new = world.devices.join("bob");
    world.add_device();
    let list = world
        .devices
        .list_of("bob", 2, |at| if at == new { 2 } else { 1 }, |at| at != BOB);
    let alice = world.devices.list("alice", 1, |_| 1);
    world.devices.at(new).apply_device_list(&alice).unwrap();
    world.devices.publish(&list);
    world.settle();
    assert_eq!(world.members(PHONE), [PHONE, LAPTOP, TABLET, new]);
    assert_eq!(world.members(new), [PHONE, LAPTOP, TABLET, new]);
    let events = world.devices.events(PHONE);
    for (device, change) in [
        (BOB, GroupDeviceChange::Removed),
        (new, GroupDeviceChange::Joined),
    ] {
        let device = world.devices.id(device);
        assert!(
            events.iter().any(|event| matches!(event,
                EventBody::Person(PersonEvent::GroupDeviceChanged { group_id, person_id, device: who, change: how, .. })
                    if *group_id == group && *person_id == conversation("bob") && *who == device && *how == change)),
            "{change:?} {events:?}"
        );
    }
    let member_changes = events.iter().filter(|event| {
        matches!(
            event,
            EventBody::GroupChanged {
                change: GroupChange::MemberAdded { .. } | GroupChange::MemberRemoved { .. },
                ..
            }
        )
    });
    assert_eq!(member_changes.count(), 0, "the person never left");

    world
        .devices
        .at(new)
        .send_group_text(&group, "new phone")
        .unwrap();
    let is_new = |body: &EventBody| matches!(body, EventBody::GroupMessage { text, .. } if text == "new phone");
    assert!(told(&mut world, PHONE).iter().any(is_new));
}

/// Alice adds a device with a list by the directory's next key, which Bob's
/// phone has not pinned.
fn held() -> (GroupWorld, String, usize) {
    let (mut world, group) = birds();
    let new = world.devices.join("alice");
    world.add_device();
    let bobs = world.devices.list("bob", 1, |_| 1);
    world.devices.at(new).apply_device_list(&bobs).unwrap();
    let list = world
        .devices
        .list("alice", 2, |at| if at == new { 2 } else { 1 });
    let list = resigned(&list);
    for device in [PHONE, LAPTOP, TABLET, new] {
        pin_both(world.devices.at(device));
        world.devices.at(device).apply_device_list(&list).unwrap();
    }
    world.settle();
    (world, group, new)
}

fn next_key_id() -> String {
    hex::encode(pigeon_core::PinnedDirectory::key_id(
        &next_key().public_key(),
    ))
}

#[test]
fn a_group_waits_at_a_list_by_an_unknown_key_until_the_host_pins_it() {
    let (mut world, group, new) = held();
    assert_eq!(world.members(TABLET), [PHONE, LAPTOP, BOB, TABLET, new]);
    let events = world.devices.events(BOB);
    let is_held = |event: &&EventBody| {
        matches!(event, EventBody::Person(PersonEvent::GroupHeld { group_id, account, signer })
            if *group_id == group && account.account == "alice" && *signer == next_key_id())
    };
    assert_eq!(events.iter().filter(is_held).count(), 1);
    world.settle();
    assert!(world.devices.events(BOB).iter().all(|e| !is_held(&e)));

    let state = world.group(BOB).unwrap();
    assert_eq!(state.members.len(), 4);
    assert_eq!(state.held.unwrap().signer, next_key_id());
    assert!(matches!(
        world.devices.at(BOB).send_group_text(&group, "hi"),
        Err(ClientError::Group(GroupError::Held))
    ));

    let id = world
        .devices
        .at(PHONE)
        .send_group_text(&group, "hi")
        .unwrap();
    world.settle();
    let view = world.devices.at(BOB).group_relay_work().unwrap().0;
    assert!(view.groups.is_empty() && view.pending.is_empty());
    let got = |event: &EventBody| matches!(event, EventBody::GroupMessage { message_id, .. } if *message_id == id);
    world.devices.reopen(BOB);
    assert!(!told(&mut world, BOB).iter().any(got));
    pin_both(world.devices.at(BOB));
    assert!(told(&mut world, BOB).iter().any(got));
    assert_eq!(world.group(BOB).unwrap().held, None);
    assert_eq!(world.members(BOB), [PHONE, LAPTOP, BOB, TABLET, new]);
}

#[test]
fn a_host_that_refuses_the_unknown_key_goes_on_without_the_change() {
    let (mut world, group, _) = held();
    let bob = world.devices.at(BOB);
    bob.refuse_group_change(&group, &"00".repeat(32)).unwrap();
    world.settle();
    assert!(world.group(BOB).unwrap().held.is_some());
    world.devices.forget_events();

    for _ in 0..2 {
        if world.group(BOB).unwrap().held.is_some() {
            let bob = world.devices.at(BOB);
            bob.refuse_group_change(&group, &next_key_id()).unwrap();
            world.settle();
        }
    }
    let state = world.group(BOB).unwrap();
    assert_eq!((state.held, state.members.len()), (None, 4));
    let events = world.devices.events(BOB);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EventBody::GroupSecurityWarning { .. }))
    );
    world.devices.at(BOB).send_group_text(&group, "hi").unwrap();
}

#[test]
fn a_new_device_is_first_left_to_the_users_own_devices() {
    let (mut world, _) = birds();
    let new = world.devices.join("bob");
    world.add_device();
    let list = world
        .devices
        .list("bob", 2, |at| if at == new { 2 } else { 1 });
    world.devices.publish(&list);
    let now = world.now;
    let mut waits = |device: usize| {
        let synced = world.devices.at(device).sync_group_devices(now).unwrap();
        let next = synced.next.map(|next| next.duration_since(now));
        (synced.took_step, next)
    };
    assert!(waits(BOB).0 && waits(TABLET).0);
    let admins = [waits(PHONE), waits(LAPTOP)];
    assert_eq!(admins.iter().filter(|(took, _)| *took).count(), 1);
    assert!(
        admins
            .iter()
            .any(|(_, wait)| *wait == Some(Duration::from_secs(10)))
    );
    assert_eq!(waits(new), (false, None), "it is not in the group");
}

#[test]
fn a_group_file_may_be_fetched_by_every_device_and_by_one_about_to_join() {
    let (mut world, group) = birds();
    let readers = |world: &mut GroupWorld| {
        let phone = world.devices.at(PHONE);
        phone.group_blob_route(&group).unwrap().readers
    };
    assert_eq!(readers(&mut world), 3);
    let new = world.devices.join("bob");
    let list = world
        .devices
        .list("bob", 2, |at| if at == new { 2 } else { 1 });
    world.devices.publish(&list);
    assert_eq!(readers(&mut world), 4);
}

#[test]
fn a_roster_fits_if_all_devices_have_a_place_or_someone_has_no_list() {
    assert!(has_room(&[Some(8); 15]));
    assert!(has_room(&[Some(1); MAX_GROUP_DEVICES]));
    assert!(!has_room(&[Some(8); 16]));
    assert!(!has_room(&[Some(1); MAX_GROUP_DEVICES + 1]));
    let mut with_an_old_app = vec![Some(8); 16];
    with_an_old_app.push(None);
    assert!(has_room(&with_an_old_app));
}

#[test]
fn a_removal_does_not_wait_for_a_device_that_never_answers() {
    let (mut world, _) = birds();
    let silent = world.devices.join("bob");
    let list = world
        .devices
        .list("bob", 2, |at| if at == silent { 2 } else { 1 });
    world.add_device();
    world.devices.publish(&list);
    world.devices.settle();
    world.off.insert(silent);
    for _ in 0..8 {
        world.now += Duration::from_secs(700);
        world.step();
    }
    let list = world.devices.list_of(
        "bob",
        3,
        |at| if at == silent { 2 } else { 1 },
        |at| at != TABLET,
    );
    for device in [PHONE, LAPTOP] {
        world.devices.at(device).apply_device_list(&list).unwrap();
    }
    assert!(
        world
            .group(PHONE)
            .unwrap()
            .persons
            .iter()
            .any(|person| !person.missing.is_empty())
    );
    let took = [PHONE, LAPTOP].map(|device| {
        let now = world.now;
        world
            .devices
            .at(device)
            .sync_group_devices(now)
            .unwrap()
            .took_step
    });
    assert!(took.contains(&true));
    for _ in 0..3 {
        world.step();
    }
    assert_eq!(world.members(PHONE), [PHONE, LAPTOP, BOB]);
}

#[test]
fn a_device_added_again_while_its_group_waits_is_connected_again() {
    let (mut world, group, new) = held();
    let everyone_else = [PHONE, LAPTOP, new];
    let bob = world.devices.id(BOB);
    let phone = world.devices.at(PHONE);
    let mut contacts = phone.contacts().iter();
    let contact = contacts.find(|contact| contact.member_id == bob).unwrap();
    let contact = contact.clone();
    phone.remove_group_member(&group, &bob).unwrap();
    world.settle();
    assert_eq!(world.members(PHONE), everyone_else);
    let phone = world.devices.at(PHONE);
    phone.add_group_member(&group, &contact).unwrap();
    world.settle();
    let state = world.group(BOB).unwrap();
    assert_eq!((state.held, state.members.len()), (None, 5));
    let view = world.devices.at(BOB).group_relay_work().unwrap().0;
    assert_eq!(view.groups.len(), 1);
    let phone = world.devices.at(PHONE);
    let id = phone.send_group_text(&group, "welcome back").unwrap();
    assert!(told(&mut world, BOB).iter().any(|event| {
        matches!(event, EventBody::GroupMessage { message_id, .. } if *message_id == id)
    }));
}
