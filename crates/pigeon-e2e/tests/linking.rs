// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Devices of people without accounts, linked with a code, over a real relay
//! (ADR 0023).

use std::time::Duration;

use pigeon_client::event::EventBody;
use pigeon_core::PersonId;
use pigeon_e2e::World;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::linked::{
    LINK_DEADLINE, agree, found, heard, is_copy, link, link_by_scanning_the_old_one, linked,
    reading, run_until, step,
};
use pigeon_e2e::scenario::{is_message, pair};

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn both_linked_devices_get_every_message_and_a_removed_one_gets_none() {
    let world = World::start();
    let mut phone = reading(&world, "Alice");
    let mut bob = reading(&world, "Bob");
    pair(&mut phone, &mut bob);
    let group = found(&mut phone, &["Bob"], &world);
    bob.expect("the group", |body| {
        matches!(body, EventBody::GroupCreated { .. })
    });

    let mut tablet = reading(&world, "Alice's tablet");
    tablet.go_online();
    link(&mut phone, &mut tablet);
    let tablet_id = tablet.client().member_id();
    run_until(
        "tablet in Bob's view",
        &mut [&mut phone, &mut tablet, &mut bob],
        |peers| {
            let known = peers[2].client().contacts().len();
            known == 2
                && peers.iter().all(|peer| {
                    group::state(peer, &group).is_some_and(|state| {
                        state.members.len() == 3 && state.admins.len() == 2 && !state.change_pending
                    })
                })
        },
    );
    let alice = bob.contact("Alice");
    let person = alice.person_id().expect("a person");
    assert!(!bob.client().is_verified(&person).expect("verified"));

    bob.send("Alice", "to both");
    phone.expect("Bob's message", |body| is_message(body, "Bob", "to both"));
    tablet.expect("Bob's message", |body| is_message(body, "Bob", "to both"));
    tablet.send("Bob", "from the tablet");
    bob.expect(
        "the tablet's message",
        |body| matches!(body, EventBody::Message { text, .. } if text == "from the tablet"),
    );
    phone.expect_within(LINK_DEADLINE, "a copy", is_copy("from the tablet"));

    group::send(&bob, &group, "group to both");
    let bob_id = bob.member_id();
    phone.expect("Bob's text", |body| is_text(body, &bob_id, "group to both"));
    tablet.expect("Bob's text", |body| is_text(body, &bob_id, "group to both"));
    group::send(&tablet, &group, "group from the tablet");
    let tablet_hex = tablet.member_id();
    for peer in [&mut bob, &mut phone] {
        peer.expect("the tablet's text", |body| {
            is_text(body, &tablet_hex, "group from the tablet")
        });
    }

    let unlinked = phone
        .client()
        .unlink_device(&tablet_id, &[])
        .expect("unlink");
    phone.kick();
    assert!(unlinked.not_told.is_empty(), "{unlinked:?}");
    run_until(
        "removal",
        &mut [&mut phone, &mut tablet, &mut bob],
        |peers| {
            let left = peers[2].client().person(&person).expect("the person");
            left.is_some_and(|left| left.effective_devices().len() == 1)
                && [0, 2].iter().all(|index| {
                    group::state(peers[*index], &group)
                        .is_some_and(|state| state.members.len() == 2 && !state.change_pending)
                })
                && linked(peers[1]).is_empty()
        },
    );
    bob.send("Alice", "after");
    group::send(&bob, &group, "group after");
    phone.expect("Bob's message", |body| is_message(body, "Bob", "after"));
    phone.expect("Bob's text", |body| is_text(body, &bob_id, "group after"));
    std::thread::sleep(Duration::from_secs(1));
    for text in ["after", "group after"] {
        assert_eq!(heard(&mut tablet, text), 0, "{text}");
    }
    assert!(tablet.client().offer_link().is_err());
}

/// The user locks the phone as soon as it says "Linked".
#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_new_device_is_linked_though_the_phone_stops_right_after() {
    let world = World::start();
    let mut phone = reading(&world, "Alice");
    phone.go_online();
    let mut tablet = reading(&world, "Alice's tablet");
    tablet.go_online();
    agree(&mut phone, &mut tablet);
    let tablet_id = tablet.client().member_id();
    phone.client().confirm_link(&tablet_id).expect("confirm");
    phone.kick();
    run_until("end of the link", &mut [&mut phone], |peers| {
        step(peers[0]).is_none()
    });
    phone.go_offline();
    run_until("linked tablet", &mut [&mut tablet], |peers| {
        linked(peers[0]).contains(&tablet_id)
    });
}

#[test]
#[ignore = "needs a built pigeon-relay, the released peer, and uv; run scripts/e2e.sh"]
fn a_contact_on_a_released_client_goes_on_chatting() {
    let world = World::start();
    let mut phone = reading(&world, "Alice");
    phone.go_online();
    let mut carol = world.released_peer("Carol");
    phone.add(carol.card(), true);
    carol.add(&phone.card());
    phone.send("Carol", "first");
    carol.expect("first");
    let group = found(&mut phone, &["Carol"], &world);
    carol.joined(&group);

    let mut tablet = reading(&world, "Alice's tablet");
    tablet.go_online();
    link_by_scanning_the_old_one(&mut phone, &mut tablet);
    phone.send("Carol", "still here");
    carol.expect("still here");
    tablet.send("Carol", "a request");
    carol.expect("a request");

    run_until(
        "tablet in the group",
        &mut [&mut phone, &mut tablet],
        |peers| {
            peers.iter().all(|peer| {
                group::state(peer, &group).is_some_and(|state| {
                    state.members.len() == 3 && state.admins.len() == 2 && !state.change_pending
                })
            })
        },
    );
    group::send(&tablet, &group, "group from the tablet");
    carol.expect("group from the tablet");
    carol.send(&group, "group from Carol");
    for peer in [&mut phone, &mut tablet] {
        peer.expect("Carol's text", |body| {
            is_text(body, carol.member_id(), "group from Carol")
        });
    }

    let device = tablet.client().member_id();
    let unlinked = phone.client().unlink_device(&device, &[]).expect("unlink");
    phone.kick();
    let carol_id = phone.contact("Carol").person_id().expect("Carol");
    let not_told: Vec<_> = unlinked
        .not_told
        .into_iter()
        .map(PersonId::Device)
        .collect();
    assert_eq!(not_told, [carol_id]);
    run_until("removal", &mut [&mut phone, &mut tablet], |peers| {
        group::state(peers[0], &group)
            .is_some_and(|state| state.members.len() == 2 && !state.change_pending)
    });
    carol.send(&group, "group after");
    phone.expect("Carol's text", |body| {
        is_text(body, carol.member_id(), "group after")
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(heard(&mut tablet, "group after"), 0);
    phone.send("Carol", "chat goes on");
    carol.expect("chat goes on");
}
