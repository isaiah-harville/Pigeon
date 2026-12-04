// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups created through the core directly, with the harness carrying the
//! Welcome drop that the group relay will carry once the client deposits and
//! fetches drops itself. Everything else travels over real relays: the join
//! material and notices in 1:1 chats, and registration, authentication, and
//! messages on the group relay.

use pigeon_client::event::EventBody;
use pigeon_core::{wire_proto as proto, ClientCommand, GroupId, SigningKeypair};
use prost::Message;

use crate::Peer;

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
    // The coordinator orders membership changes; nothing here waits for
    // its receipts, so any key will do.
    let coordinator = SigningKeypair::from_seed(&[0x61; 32]).public_key();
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
