// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A group reaction, set and then removed, over a real group relay.

use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::pair;
use pigeon_e2e::{Peer, World};

fn react(peer: &Peer, group: &str, message_id: &str, reaction: Option<&str>) {
    peer.client()
        .send_group_reaction(group, message_id, reaction)
        .expect("send a group reaction");
    peer.kick();
}

fn is_reaction(body: &EventBody, from: &str, to: &str, emoji: Option<&str>) -> bool {
    matches!(body, EventBody::GroupReaction { from: sender, message_id, reaction, .. }
        if sender.member_id == from && message_id == to && reaction.as_deref() == emoji)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_reaction_and_its_removal_reach_the_other_member() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    let (alice_id, bob_id) = (alice.member_id(), bob.member_id());
    let message_id = group::send(&alice, &group, "nest at dawn");
    bob.expect("Alice's group text", |b| {
        is_text(b, &alice_id, "nest at dawn")
    });

    react(&bob, &group, &message_id, Some("👍"));
    alice.expect("Bob's reaction", |b| {
        is_reaction(b, &bob_id, &message_id, Some("👍"))
    });
    react(&bob, &group, &message_id, None);
    alice.expect("Bob's removal", |b| {
        is_reaction(b, &bob_id, &message_id, None)
    });
}
