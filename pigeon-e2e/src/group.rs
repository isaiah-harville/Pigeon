// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups created through the core directly, with the harness carrying the
//! Welcome drop that the group relay will carry once the client deposits and
//! fetches drops itself. Everything else travels over real relays: the join
//! material and notices in 1:1 chats, and registration, authentication, and
//! messages on the group relay.

use std::time::{Duration, Instant};

use pigeon_client::event::EventBody;
use pigeon_core::{wire_proto as proto, ClientCommand, GroupId};
use prost::Message;

use crate::{Peer, DEADLINE};

/// The group's 32-byte id.
pub type Group = [u8; 32];

/// `owner` creates a group of itself and `members` on `relay_url`. Each
/// member must be a mutual contact of the owner with an open 1:1 chat.
/// Returns once every member has joined.
pub fn create(owner: &mut Peer, members: &mut [&mut Peer], relay_url: &str) -> Group {
    let identities = members
        .iter()
        .map(|member| member.client().public_identity())
        .collect();
    let coordinator = owner.coordinator_key(relay_url);
    owner.core(
        ClientCommand::create_group(
            "e2e-create-group",
            "Birds",
            identities,
            relay_url,
            coordinator,
            false,
        )
        .expect("create group command"),
    );
    owner.kick();
    let (item_id, welcome) = owner.wait_for_item(
        "the Welcome drop, after every member's join material arrived",
        proto::OutboundKind::GroupWelcomeDrop,
    );
    let welcome = proto::GroupWelcomeDrop::decode(welcome.as_slice())
        .expect("a Welcome drop")
        .welcome;
    owner.core(
        ClientCommand::acknowledge_effects("e2e-welcome-deposited", vec![item_id], Vec::new())
            .expect("acknowledge command"),
    );
    owner.kick();
    for member in members.iter_mut() {
        member.wait_for_item(
            "the Welcome notice and its fetch",
            proto::OutboundKind::GroupWelcomeFetch,
        );
        member.core(
            ClientCommand::apply_group_welcome_drop("e2e-welcome-fetched", welcome.clone())
                .expect("Welcome drop command"),
        );
        member.kick();
    }
    let group: Group = owner.client().core_snapshot().expect("snapshot").groups[0]
        .group_id
        .as_slice()
        .try_into()
        .expect("a 32-byte group id");
    for member in members.iter() {
        member.wait_until("it joined the group", |client| {
            client
                .core_snapshot()
                .is_ok_and(|snapshot| snapshot.groups.iter().any(|g| g.group_id == group))
        });
    }
    group
}

/// Queues a group text and wakes the group relay connection.
pub fn send(peer: &Peer, group: Group, text: &str) {
    peer.core(
        ClientCommand::send_group_text(
            format!("e2e-group-text:{text}"),
            GroupId::from_bytes(group),
            text.as_bytes().to_vec(),
            "",
        )
        .expect("group text command"),
    );
    peer.kick();
}

/// Whether `body` is the group text `text` from the member `from` (hex).
pub fn is_text(body: &EventBody, from: &str, text: &str) -> bool {
    matches!(body, EventBody::GroupMessage { from: sender, text: said, .. } if sender == from && said == text)
}

/// How many copies of the group text `text` from `from` the host recorded.
pub fn copies(peer: &mut Peer, from: &str, text: &str) -> usize {
    peer.recorded()
        .iter()
        .filter(|event| is_text(&event.body, from, text))
        .count()
}

/// What a failed wait shows of one peer: its view of the group and the kinds
/// of the outbound items it still holds.
fn summary(peer: &Peer, group: Group) -> String {
    let pending: Vec<_> = peer
        .client()
        .core_snapshot()
        .expect("snapshot")
        .pending_outbound
        .iter()
        .map(|item| format!("{:?}", proto::OutboundKind::try_from(item.kind)))
        .collect();
    match state(peer, group) {
        Some(state) => format!(
            "name {:?}, epoch {}, revision {}, coordinator sequence {}, admins {}, pending {pending:?}",
            state.name,
            state.epoch,
            state.policy_revision,
            state.coordinator_sequence,
            state.admin_identities.len()
        ),
        None => format!("no group, pending {pending:?}"),
    }
}

/// `peer`'s view of the group, once it has one.
pub fn state(peer: &Peer, group: Group) -> Option<proto::GroupState> {
    peer.client()
        .core_snapshot()
        .expect("snapshot")
        .groups
        .into_iter()
        .find(|state| state.group_id == group)
}

/// Whether `state` names `member` an admin.
pub fn is_admin(state: &proto::GroupState, member: &Peer) -> bool {
    let identity = member.client().public_identity().to_vec();
    state.admin_identities.contains(&identity)
}

/// `admin` stages a promotion of `member`, without waking its connection.
/// A retry needs a new `attempt`, or the core answers it as the same command.
pub fn promote(admin: &Peer, group: Group, member: &Peer, attempt: u32) {
    let identity = member.client().public_identity();
    admin.core(
        ClientCommand::promote_group_admin(
            format!("e2e-promote:{}:{attempt}", member.member_id()),
            GroupId::from_bytes(group),
            identity,
        )
        .expect("promote command"),
    );
}

/// The owner stages a rename, without waking its connection. A retry needs
/// a new `attempt`, or the core answers it as the same command.
pub fn rename(owner: &Peer, group: Group, name: &str, attempt: u32) {
    owner.core(
        ClientCommand::rename_group(
            format!("e2e-rename:{name}:{attempt}"),
            GroupId::from_bytes(group),
            name,
        )
        .expect("rename command"),
    );
}

/// The claimed base epoch of `peer`'s pending coordinator submission.
pub fn submitted_on(peer: &Peer) -> Option<u64> {
    peer.client()
        .core_snapshot()
        .expect("snapshot")
        .pending_outbound
        .into_iter()
        .filter(|item| item.kind == proto::OutboundKind::GroupCoordinator as i32)
        .find_map(|item| proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).ok())
        .map(|submission| submission.claimed_base_epoch)
}

/// Waits until no peer has a coordinator submission left, all of them hold
/// the same epoch, policy revision, and coordinator sequence, and `done`
/// holds for that state. Returns the state.
pub fn settled(
    peers: &[&Peer],
    group: Group,
    what: &str,
    done: impl Fn(&proto::GroupState) -> bool,
) -> proto::GroupState {
    let started = Instant::now();
    loop {
        let states: Vec<_> = peers.iter().map(|peer| state(peer, group)).collect();
        let quiet = peers.iter().all(|peer| submitted_on(peer).is_none());
        if let (true, Some(Some(first))) = (quiet, states.first()) {
            let agreed = states.iter().all(|state| {
                state.as_ref().is_some_and(|state| {
                    (
                        state.epoch,
                        state.policy_revision,
                        state.coordinator_sequence,
                    ) == (
                        first.epoch,
                        first.policy_revision,
                        first.coordinator_sequence,
                    ) && done(state)
                })
            });
            if agreed {
                return first.clone();
            }
        }
        if started.elapsed() > DEADLINE {
            let seen: Vec<_> = peers.iter().map(|peer| summary(peer, group)).collect();
            panic!("{what} did not happen within {DEADLINE:?}; peers: {seen:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
