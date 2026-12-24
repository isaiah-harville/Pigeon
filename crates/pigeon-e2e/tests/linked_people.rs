// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups of people with linked devices, over a real relay (ADR 0024).

use std::time::Duration;

use pigeon_client::event::EventBody;
use pigeon_e2e::World;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::linked::{found, heard, link, reading, run_until};
use pigeon_e2e::scenario::pair;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_lost_phone_that_owns_the_group_reads_nothing_more_and_the_tablet_goes_on() {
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
    run_until(
        "tablet in the group",
        &mut [&mut phone, &mut tablet, &mut bob],
        |peers| {
            peers.iter().all(|peer| {
                group::state(peer, &group).is_some_and(|state| {
                    state.members.len() == 3 && state.persons.len() == 2 && !state.change_pending
                })
            })
        },
    );

    let lost = phone.client().member_id();
    let unlinked = tablet.client().unlink_device(&lost, &[]).expect("unlink");
    assert!(unlinked.still_in_groups.is_empty(), "{unlinked:?}");
    tablet.kick();
    run_until("removal", &mut [&mut tablet, &mut bob], |peers| {
        peers.iter().all(|peer| {
            group::state(peer, &group)
                .is_some_and(|state| state.members.len() == 2 && !state.change_pending)
        })
    });

    group::send(&bob, &group, "after the loss");
    let bob_id = bob.member_id();
    tablet.expect("Bob's text", |body| {
        is_text(body, &bob_id, "after the loss")
    });
    group::rename(&tablet, &group, "Owls");
    group::settled(&[&bob], &group, "the new name", |state| {
        state.name == "Owls"
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(heard(&mut phone, "after the loss"), 0);
    let left = group::state(&phone, &group);
    assert!(left.is_none_or(|state| state.name != "Owls"));
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_plain_members_tablet_joins_without_anyone_approving_it() {
    let world = World::start();
    let mut alice = reading(&world, "Alice");
    let mut bob = reading(&world, "Bob");
    pair(&mut alice, &mut bob);
    let group = found(&mut alice, &["Bob"], &world);
    bob.expect("the group", |body| {
        matches!(body, EventBody::GroupCreated { .. })
    });
    let mut tablet = reading(&world, "Bob's tablet");
    tablet.go_online();
    link(&mut bob, &mut tablet);
    run_until(
        "tablet in the group",
        &mut [&mut alice, &mut bob, &mut tablet],
        |peers| {
            peers.iter().all(|peer| {
                group::state(peer, &group).is_some_and(|state| {
                    state.members.len() == 3 && state.persons.len() == 2 && !state.change_pending
                })
            })
        },
    );
    group::send(&alice, &group, "to everyone");
    let alice_id = alice.member_id();
    for peer in [&mut bob, &mut tablet] {
        peer.expect("Alice's text", |body| {
            is_text(body, &alice_id, "to everyone")
        });
    }
}
