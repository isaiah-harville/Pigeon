// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Welcome drops (ADR 0005) over a real group relay: the owner deposits one
//! Welcome on its authenticated group connection, and each new member fetches
//! it by locator on a socket of its own before it is a member.

use std::time::Instant;

use pigeon_client::relay::wire::MAX_CIPHERTEXT_CHARS;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::scenario::{is_delivered, is_message};
use pigeon_e2e::{Peer, World};

/// New members besides the owner: enough that the group's Welcome is larger
/// than a relay mailbox entry, so no 1:1 chat could carry it.
const JOINERS: usize = 13;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_whose_welcome_exceeds_a_mailbox_entry_forms_over_the_relay() {
    let world = World::start();
    // The relay admits 32 sockets per address, and every peer here connects
    // from loopback. Members keep their mailboxes on a second relay, so the
    // group relay carries only their group traffic and deposits to the owner.
    let mailboxes = world.another_relay("members");
    let mut owner = world.peer("Owner");
    owner.go_online();
    let mut members: Vec<Peer> = (0..JOINERS)
        .map(|index| world.peer_on(&format!("Member{index}"), &[mailboxes.url()]))
        .collect();
    for (index, member) in members.iter_mut().enumerate() {
        let name = format!("Member{index}");
        owner.add(&member.card(), true);
        member.add(&owner.card(), true);
        member.go_online();
        owner.send(&name, "first");
        member.expect("the owner's first message", |b| {
            is_message(b, "Owner", "first")
        });
        owner.expect("the member's receipt", |b| is_delivered(b, &name));
    }

    let started = Instant::now();
    let mut joiners: Vec<&mut Peer> = members.iter_mut().collect();
    let group = group::create(&mut owner, &mut joiners, &world.relay_url());
    eprintln!(
        "a group of {} formed over the relay in {:?}",
        JOINERS + 1,
        started.elapsed()
    );

    let drops = world.relay.welcome_drops();
    assert_eq!(drops.len(), 1, "one Welcome drop for the whole group");
    eprintln!(
        "the Welcome drop is {} bytes; a mailbox entry holds {MAX_CIPHERTEXT_CHARS} base64 characters",
        drops[0]
    );
    assert!(
        drops[0] > MAX_CIPHERTEXT_CHARS,
        "the Welcome ({} bytes) would fit a mailbox entry; add joiners",
        drops[0]
    );

    let owner_id = owner.member_id();
    group::send(&owner, group, "hello, flock");
    for member in &mut members {
        member.expect("the owner's group message", |b| {
            is_text(b, &owner_id, "hello, flock")
        });
    }
}
