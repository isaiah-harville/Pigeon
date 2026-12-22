// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Delivery receipts for a group message over a real group relay.

use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::pair;
use pigeon_e2e::World;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_member_who_recorded_a_group_text_is_counted_by_its_sender() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    let alice_id = alice.member_id();
    let id = group::send(&alice, &group, "nest at dawn");
    bob.expect("Alice's group text", |b| {
        is_text(b, &alice_id, "nest at dawn")
    });

    let waited = alice.expect("Bob's group receipt", |b| {
        matches!(b, EventBody::GroupDelivered { message_id, delivered: 1, intended: 1, .. }
            if *message_id == id)
    });
    eprintln!("latency: a group delivery receipt took {waited:?}");
}
