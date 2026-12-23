// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups of people with several devices, over a real group relay.

use std::time::{Duration, Instant};

use pigeon_client::client::Group;
use pigeon_client::directory::conversation_id;
use pigeon_client::event::{EventBody, GroupChange, GroupDeviceChange, PersonEvent};
use pigeon_e2e::attachment::{content, fetch, file, receive, send_to_group};
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::person::{
    add, device, give, next_directory_key, person, pin, pin_next_key, signed_list, signed_list_by,
};
use pigeon_e2e::{Peer, World};

/// A device of someone who has another waits up to 30 seconds for each
/// envelope between the two, so the relay cannot link them by time.
const DEVICES_DEADLINE: Duration = Duration::from_secs(180);

/// Waits until each of `peers` has a group of exactly these devices.
fn has_devices(peers: &[&Peer], group: &str, devices: &[&Peer], what: &str) {
    let mut wanted: Vec<_> = devices.iter().map(|device| device.member_id()).collect();
    wanted.sort();
    let started = Instant::now();
    loop {
        let states: Vec<Option<Group>> = peers.iter().map(|p| group::state(p, group)).collect();
        let done = states.iter().all(|state| {
            state.as_ref().is_some_and(|state| {
                let mut members = state.members.clone();
                members.sort();
                members == wanted && !state.change_pending
            })
        });
        if done {
            eprintln!("latency: {what}: {:?}", started.elapsed());
            return;
        }
        assert!(
            started.elapsed() < DEVICES_DEADLINE,
            "{what} did not happen; peers: {states:#?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Everyone gets everyone's list, and each person writes to each other one.
fn introduce(people: &mut [(&str, Vec<&mut Peer>)]) {
    let lists: Vec<_> = people
        .iter()
        .map(|(name, devices)| {
            let devices: Vec<_> = devices.iter().map(|device| (&**device, 1)).collect();
            signed_list(name, 1, &devices)
        })
        .collect();
    let names: Vec<_> = people.iter().map(|(name, _)| *name).collect();
    for (name, devices) in people.iter() {
        for device in devices {
            lists.iter().for_each(|list| give(list, &[device]));
            let others = names.iter().filter(|other| *other != name);
            others.for_each(|other| add(device, other));
        }
    }
    for from in 0..people.len() {
        for to in names.iter().filter(|to| **to != names[from]) {
            let first = &people[from].1[0];
            let hello = format!("{} here", names[from]);
            first.client().send_text(&person(to), &hello).expect("hi");
            first.kick();
        }
    }
    for (name, devices) in people.iter_mut() {
        for other in names.iter().filter(|other| *other != name) {
            let from = conversation_id(&person(other));
            for device in devices.iter_mut() {
                device.expect("a first message", |body| {
                    matches!(body, EventBody::Message { from: sender, .. } if sender.conversation_id == from)
                });
            }
        }
    }
}

fn wait_for_chat(owner: &Peer, member: &Peer) {
    let id = member.member_id();
    owner.wait_until("an open chat", |client| {
        let chats = client.chats().expect("chats");
        chats.get(&id).is_some_and(|chat| chat.open)
    });
}

fn found(world: &World, owner: &mut Peer, members: &mut [&mut Peer]) -> String {
    for member in members.iter() {
        wait_for_chat(owner, member);
    }
    group::create(owner, members, &world.relay_url())
}

fn device_change(
    name: &str,
    device: &Peer,
    change: GroupDeviceChange,
) -> impl Fn(&EventBody) -> bool {
    let (person, device) = (conversation_id(&person(name)), device.member_id());
    move |body| {
        matches!(body, EventBody::Person(PersonEvent::GroupDeviceChanged {
            person_id, device: who, change: how, ..
        }) if *person_id == person && *who == device && *how == change)
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn every_device_of_everyone_is_in_the_group_and_fetches_the_same_file() {
    let world = World::start();
    let mut phone = device(&world, "Alice's phone", "alice");
    let mut laptop = device(&world, "Alice's laptop", "alice");
    let mut bobs =
        ["phone", "tablet", "watch"].map(|label| device(&world, &format!("Bob's {label}"), "bob"));
    introduce(&mut [
        ("alice", vec![&mut phone, &mut laptop]),
        ("bob", bobs.iter_mut().collect()),
    ]);
    let group = found(&world, &mut phone, &mut [&mut bobs[0]]);
    let all = [&phone, &laptop, &bobs[0], &bobs[1], &bobs[2]];
    has_devices(&all, &group, &all, "five devices of two people joined");
    let state = group::state(&laptop, &group).expect("the group");
    assert_eq!(state.persons.len(), 2);
    assert!(state.persons.iter().all(|person| person.is_confirmed));

    group::send(&phone, &group, "from my phone");
    let phone_id = phone.member_id();
    laptop.expect("this user's own message", |body| {
        matches!(body, EventBody::GroupMessage { from, text, .. }
            if from.is_me && from.member_id == phone_id && text == "from my phone")
    });
    let photo = content(300_000);
    let (id, _) = send_to_group(
        &phone,
        &group,
        "a photo",
        &photo,
        &file("image/jpeg", "bird.jpg"),
    );
    for device in bobs.iter_mut().chain([&mut laptop]) {
        let (_, attachments) = receive(device, &id);
        let fetched = fetch(device, &attachments[0]).expect("fetch the photo");
        assert!(fetched == photo, "{} got other bytes", device.name());
    }

    group::send(&bobs[1], &group, "from the tablet");
    let tablet = bobs[1].member_id();
    let bob = conversation_id(&person("bob"));
    for device in [&mut phone, &mut laptop] {
        device.expect("the tablet's message", |body| {
            is_text(body, &tablet, "from the tablet")
                && matches!(body, EventBody::GroupMessage { from, .. }
                    if from.person_id.as_ref() == Some(&bob) && !from.is_me)
        });
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_device_is_added_removed_and_rejected_in_a_group_that_goes_on() {
    let world = World::start();
    let mut alice = device(&world, "Alice", "alice");
    let mut phone = device(&world, "Bob's phone", "bob");
    introduce(&mut [("alice", vec![&mut alice]), ("bob", vec![&mut phone])]);
    let group = found(&world, &mut alice, &mut [&mut phone]);

    let mut watch = device(&world, "Bob's watch", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&watch]);
    let list = signed_list("bob", 2, &[(&phone, 1), (&watch, 2)]);
    give(&list, &[&alice, &phone, &watch]);
    let all = [&alice, &phone, &watch];
    has_devices(&all, &group, &all, "a listed device joined");
    let joined = device_change("bob", &watch, GroupDeviceChange::Joined);
    alice.expect("the notice of the new device", joined);
    group::send(&alice, &group, "to all three");
    let alice_id = alice.member_id();
    for device in [&mut phone, &mut watch] {
        device.expect("the message", |b| is_text(b, &alice_id, "to all three"));
    }

    let list = signed_list("bob", 3, &[(&phone, 1)]);
    give(&list, &[&alice, &phone]);
    let left = [&alice, &phone];
    has_devices(&left, &group, &left, "a device no longer listed left");
    let removed = device_change("bob", &watch, GroupDeviceChange::Removed);
    alice.expect("the notice of the removed device", removed);

    let stranger = device(&world, "Stranger", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&stranger]);
    let list = signed_list("bob", 4, &[(&phone, 1), (&stranger, 4)]);
    give(&list, &[&alice, &phone, &stranger]);
    let with_stranger = [&alice, &phone, &stranger];
    has_devices(&with_stranger, &group, &with_stranger, "a stranger joined");
    let stranger_id = stranger.client().member_id();
    phone.client().reject_device(&stranger_id).expect("reject");
    phone.kick();
    let left = [&alice, &phone];
    has_devices(&left, &group, &left, "a rejected device left");
    let rejected = device_change("bob", &stranger, GroupDeviceChange::Rejected);
    alice.expect("the notice of the rejected device", rejected);

    group::send(&alice, &group, "for Bob alone");
    phone.expect("the last message", |b| {
        is_text(b, &alice_id, "for Bob alone")
    });
    for mut device in [watch, stranger] {
        assert_eq!(group::copies(&mut device, &alice_id, "for Bob alone"), 0);
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn an_admin_acts_from_their_second_device_also_after_losing_the_first() {
    let world = World::start();
    let mut phone = device(&world, "Alice's phone", "alice");
    let mut laptop = device(&world, "Alice's laptop", "alice");
    let mut bob = device(&world, "Bob", "bob");
    let mut carol = device(&world, "Carol", "carol");
    introduce(&mut [
        ("alice", vec![&mut phone, &mut laptop]),
        ("bob", vec![&mut bob]),
        ("carol", vec![&mut carol]),
    ]);
    let group = found(&world, &mut phone, &mut [&mut bob]);
    let all = [&phone, &laptop, &bob];
    has_devices(&all, &group, &all, "the second device joined");

    group::rename(&laptop, &group, "Finches");
    laptop.kick();
    let laptop_id = laptop.member_id();
    bob.expect("the rename", |body| {
        matches!(body, EventBody::GroupChanged { by, change: GroupChange::Renamed { name }, .. }
            if *by == laptop_id && name == "Finches")
    });

    phone.go_offline();
    let list = signed_list("alice", 2, &[(&laptop, 1)]);
    give(&list, &[&laptop, &bob, &carol]);
    let left = [&laptop, &bob];
    has_devices(&left, &group, &left, "the lost phone left");
    wait_for_chat(&laptop, &carol);
    {
        let mut client = laptop.client();
        let mut contacts = client.contacts().iter();
        let contact = contacts.find(|known| known.member_id == carol.member_id());
        let contact = contact.expect("Carol is a contact").clone();
        client
            .add_group_member(&group, &contact)
            .expect("add Carol");
    }
    laptop.kick();
    let all = [&laptop, &bob, &carol];
    has_devices(&all, &group, &all, "a member added from the second device");
    let carol_person = conversation_id(&person("carol"));
    bob.expect("Carol's joining", |body| {
        matches!(body, EventBody::GroupChanged {
            person_id: Some(person), change: GroupChange::MemberAdded { .. }, ..
        } if *person == carol_person)
    });
    group::send(&carol, &group, "hello, finches");
    let carol_id = carol.member_id();
    for device in [&mut laptop, &mut bob] {
        device.expect("Carol's message", |b| {
            is_text(b, &carol_id, "hello, finches")
        });
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_held_at_a_change_by_an_unknown_key_goes_on_once_the_key_is_pinned() {
    let world = World::start();
    let mut phone = device(&world, "Alice's phone", "alice");
    let mut bob = device(&world, "Bob", "bob");
    introduce(&mut [("alice", vec![&mut phone]), ("bob", vec![&mut bob])]);
    let group = found(&world, &mut phone, &mut [&mut bob]);

    let laptop = device(&world, "Alice's laptop", "alice");
    pin_next_key(&phone);
    pin_next_key(&laptop);
    give(&signed_list("bob", 1, &[(&bob, 1)]), &[&laptop]);
    let devices = [(&phone, 1), (&laptop, 2)];
    let list = signed_list_by(&next_directory_key(), "alice", 2, &devices);
    give(&list, &[&phone, &laptop]);
    has_devices(
        &[&phone, &laptop],
        &group,
        &[&phone, &laptop, &bob],
        "the laptop joined",
    );
    bob.wait_until("the hold", |client| {
        let groups = client.groups().expect("groups");
        groups.iter().any(|group| group.held.is_some())
    });
    group::send(&laptop, &group, "while Bob waits");
    bob.crash();
    bob.reopen();
    pin(&bob);
    bob.go_online();
    bob.wait_until("the hold after a restart", |client| {
        let groups = client.groups().expect("groups");
        groups.iter().any(|group| group.held.is_some())
    });

    pin_next_key(&bob);
    has_devices(
        &[&bob],
        &group,
        &[&phone, &laptop, &bob],
        "the held group went on",
    );
    let laptop_id = laptop.member_id();
    bob.expect("what was sent meanwhile", |body| {
        is_text(body, &laptop_id, "while Bob waits")
    });
}
