// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! People who know each other, with several devices, in one group.

use std::time::{Duration, Instant};

use pigeon_client::client::Group;
use pigeon_client::directory::conversation_id;
use pigeon_client::event::{EventBody, GroupDeviceChange, PersonEvent};

use crate::group;
use crate::person::{add, give, person, signed_list};
use crate::{Peer, World};

/// A device of someone who has another waits up to 30 seconds for each
/// envelope between the two, so the relay cannot link them by time.
pub const DEVICES_DEADLINE: Duration = Duration::from_secs(180);

/// Waits until each of `peers` has a group of exactly these devices.
pub fn has_devices(peers: &[&Peer], group: &str, devices: &[&Peer], what: &str) {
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
pub fn introduce(people: &mut [(&str, Vec<&mut Peer>)]) {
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

pub fn wait_for_chat(owner: &Peer, member: &Peer) {
    let id = member.member_id();
    owner.wait_until("an open chat", |client| {
        let chats = client.chats().expect("chats");
        chats.get(&id).is_some_and(|chat| chat.open)
    });
}

pub fn found(world: &World, owner: &mut Peer, members: &mut [&mut Peer]) -> String {
    for member in members.iter() {
        wait_for_chat(owner, member);
    }
    group::create(owner, members, &world.relay_url())
}

pub fn device_change(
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
