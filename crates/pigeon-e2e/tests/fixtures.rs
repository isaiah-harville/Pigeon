// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Self-tests of the harness fixtures against the real relay and proxy.

use pigeon_client::event::EventBody;
use pigeon_e2e::World;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn the_relay_restarts_on_the_same_state_dir_and_keeps_an_undelivered_envelope() {
    let mut world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    alice.add(&bob.card(), true);
    bob.add(&alice.card(), true);
    alice.go_online();
    bob.go_online();
    alice.send("Bob", "before the restart");
    bob.expect(
        "Alice's first message",
        |b| matches!(b, EventBody::Message { text, .. } if text == "before the restart"),
    );
    bob.crash();

    alice.send("Bob", "kept across the restart");
    alice.wait_until("the relay stored the message", |client| {
        client.pending_deposits().unwrap().is_empty()
    });
    world.relay.restart();

    bob.reopen();
    bob.go_online();
    bob.expect(
        "the message the relay kept",
        |b| matches!(b, EventBody::Message { text, .. } if text == "kept across the restart"),
    );
    alice.expect(
        "Bob's receipt after Alice reconnects",
        |b| matches!(b, EventBody::Delivered { to, .. } if to.name == "Bob"),
    );
}
