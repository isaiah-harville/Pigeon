// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups through the client's groups API, over real relays: the join
//! material and locator notices in 1:1 chats; registration, authentication,
//! the Welcome drop, commits, and messages on the group relay.

use std::time::{Duration, Instant};

use pigeon_client::client::Group;
use pigeon_client::event::EventBody;

use crate::scenario::{is_delivered, is_message};
use crate::{Peer, Site, World, DEADLINE};

/// The group's id, hex.
pub type GroupId = String;

/// An owner on the world's relay and `joiners` members who keep their
/// mailboxes on `mailboxes`, each a mutual contact of the owner with an
/// open chat. The relay admits 32 sockets per address and every peer
/// connects from loopback, so members of a large group keep their mailboxes
/// on another relay and the group relay carries only their group traffic.
pub fn flock(world: &World, mailboxes: &Site, joiners: usize) -> (Peer, Vec<Peer>) {
    let mut owner = world.peer("Owner");
    owner.go_online();
    let mut members: Vec<Peer> = (0..joiners)
        .map(|index| world.peer_on(&format!("Member{index}"), &[mailboxes.url()]))
        .collect();
    for member in &mut members {
        let name = member.name().to_owned();
        owner.add(&member.card(), true);
        member.add(&owner.card(), true);
        member.go_online();
        owner.send(&name, "first");
        member.expect("the owner's first message", |b| {
            is_message(b, "Owner", "first")
        });
        owner.expect("the member's receipt", |b| is_delivered(b, &name));
    }
    (owner, members)
}

/// `owner` creates a group of itself and `members` on `relay_url` and
/// returns once every member has joined.
pub fn create(owner: &mut Peer, members: &mut [&mut Peer], relay_url: &str) -> GroupId {
    start(owner, members, relay_url);
    joined(owner, members)
}

/// `owner` asks to create a group of itself and `members` on `relay_url`,
/// with the coordinator key read from that relay, and wakes its hub.
pub fn start(owner: &Peer, members: &[&mut Peer], relay_url: &str) {
    let coordinator = owner.coordinator_key(relay_url);
    let contacts: Vec<_> = members
        .iter()
        .map(|member| owner.contact(member.name()))
        .collect();
    owner
        .client()
        .create_group("Birds", &contacts, relay_url, coordinator)
        .expect("create a group");
    owner.kick();
}

/// Waits for the owner's `GroupCreated` event and then every member's.
/// Returns the group's id.
pub fn joined(owner: &mut Peer, members: &mut [&mut Peer]) -> GroupId {
    let owner_id = owner.member_id();
    owner.expect(
        "the group it created",
        |b| matches!(b, EventBody::GroupCreated { owner, .. } if *owner == owner_id),
    );
    let group = created(owner).pop().expect("the owner recorded its group");
    for member in members.iter_mut() {
        member.expect(
            "it joined the group",
            |b| matches!(b, EventBody::GroupCreated { group_id, .. } if *group_id == group),
        );
    }
    group
}

/// The ids of every `GroupCreated` event `peer` recorded, oldest first.
pub fn created(peer: &mut Peer) -> Vec<GroupId> {
    peer.recorded()
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::GroupCreated { group_id, .. } => Some(group_id.clone()),
            _ => None,
        })
        .collect()
}

/// Queues a group text, wakes the hub, and returns the message id.
pub fn send(peer: &Peer, group: &str, text: &str) -> String {
    let id = peer
        .client()
        .send_group_text(group, text)
        .expect("send a group text");
    peer.kick();
    id
}

/// Whether `body` is the group text `text` from the member `from` (hex).
pub fn is_text(body: &EventBody, from: &str, text: &str) -> bool {
    matches!(body, EventBody::GroupMessage { from: sender, text: said, .. } if sender.member_id == from && said == text)
}

/// How many copies of the group text `text` from `from` the host recorded.
pub fn copies(peer: &mut Peer, from: &str, text: &str) -> usize {
    peer.recorded()
        .iter()
        .filter(|event| is_text(&event.body, from, text))
        .count()
}

/// `peer`'s view of the group, once it has one.
pub fn state(peer: &Peer, group: &str) -> Option<Group> {
    peer.client().group(group).ok()
}

/// Whether `state` names `member` an admin.
pub fn is_admin(state: &Group, member: &Peer) -> bool {
    state.admins.contains(&member.member_id())
}

/// `admin` asks to promote `member`, without waking its hub.
pub fn promote(admin: &Peer, group: &str, member: &Peer) {
    admin
        .client()
        .promote_group_admin(group, &member.member_id())
        .expect("promote a member");
}

/// `admin` asks to rename the group, without waking its hub.
pub fn rename(admin: &Peer, group: &str, name: &str) {
    admin
        .client()
        .rename_group(group, name)
        .expect("rename the group");
}

/// Waits until no peer has a change waiting for the coordinator, all of
/// them hold the same epoch and policy revision, and `done` holds for that
/// view. Returns it.
pub fn settled(peers: &[&Peer], group: &str, what: &str, done: impl Fn(&Group) -> bool) -> Group {
    let started = Instant::now();
    loop {
        let states: Vec<_> = peers.iter().map(|peer| state(peer, group)).collect();
        if let Some(Some(first)) = states.first() {
            let agreed = states.iter().all(|state| {
                state.as_ref().is_some_and(|state| {
                    !state.change_pending
                        && (state.epoch, state.revision) == (first.epoch, first.revision)
                        && done(state)
                })
            });
            if agreed {
                return first.clone();
            }
        }
        if started.elapsed() > DEADLINE {
            panic!("{what} did not happen within {DEADLINE:?}; peers: {states:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
