// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Upgrading a group of devices to one that holds linked people, over a real
//! relay (ADR 0024).

use std::time::Duration;

use pigeon_client::client::{ClientError, GroupError, GroupUpgrade, GroupUpgradeStep as Step};
use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::linked::{found, heard, link, reading, run_until};
use pigeon_e2e::scenario::{is_delivered, pair};
use pigeon_e2e::{Peer, World};

fn upgrade(peer: &Peer, group: &str) -> GroupUpgrade {
    let client = peer.client();
    client.group_upgrade(group).expect("the group's upgrade")
}

fn start(peer: &Peer, group: &str, world: &World) {
    let coordinator = peer.coordinator_key(&world.relay_url());
    peer.client()
        .upgrade_group(group, coordinator)
        .expect("start the upgrade");
    peer.kick();
}

fn say(from: &Peer, to: &mut Peer, group: &str, text: &str) {
    group::send(from, group, text);
    let id = from.member_id();
    to.expect(text, |body| is_text(body, &id, text));
}

/// Waits until every peer is in the group that took the place of `old`.
fn upgraded(peers: &mut [&mut Peer], old: &str) -> String {
    run_until("upgraded group", peers, |peers| {
        peers.iter().all(|peer| {
            let known = upgrade(peer, old);
            let new = known.other_group.filter(|_| known.step == Step::Upgraded);
            new.and_then(|new| group::state(peer, &new))
                .is_some_and(|state| state.members.len() == peers.len() && !state.change_pending)
        })
    });
    let new = upgrade(peers[0], old).other_group.expect("the new group");
    for peer in peers {
        assert_eq!(upgrade(peer, &new).other_group.as_deref(), Some(old));
        let closed = peer.client().send_group_text(old, "too late");
        assert!(matches!(
            closed,
            Err(ClientError::Group(GroupError::Inactive))
        ));
    }
    new
}

#[test]
#[ignore = "needs a built pigeon-relay, the released peer, and uv; run scripts/e2e.sh"]
fn a_group_waits_for_a_released_client_and_upgrades_once_it_is_gone() {
    let world = World::start();
    let mut alice = reading(&world, "Alice");
    let mut bob = reading(&world, "Bob");
    pair(&mut alice, &mut bob);
    let mut carol = world.released_peer("Carol");
    alice.add(carol.card(), true);
    carol.add(&alice.card());
    alice.send("Carol", "hello, Carol");
    carol.expect("hello, Carol");
    alice.expect("Carol's receipt", |body| is_delivered(body, "Carol"));

    let old = found(&mut alice, &["Bob", "Carol"], &world);
    bob.expect("the group", |body| {
        matches!(body, EventBody::GroupCreated { .. })
    });
    carol.joined(&old);
    let carol_id = carol.member_id().to_owned();
    say(&bob, &mut alice, &old, "Bob before");
    carol.send(&old, "Carol before");
    alice.expect("Carol's text", |body| {
        is_text(body, &carol_id, "Carol before")
    });
    let known = upgrade(&alice, &old);
    assert_eq!(known.step, Step::Ready);
    assert_eq!(known.waiting_for, std::slice::from_ref(&carol_id));

    start(&alice, &old, &world);
    say(&alice, &mut bob, &old, "Alice meanwhile");
    carol.expect("Alice meanwhile");
    carol.send(&old, "Carol meanwhile");
    bob.expect("Carol's text", |body| {
        is_text(body, &carol_id, "Carol meanwhile")
    });
    say(&bob, &mut alice, &old, "Bob meanwhile");
    carol.expect("Bob meanwhile");
    assert_eq!(upgrade(&alice, &old).step, Step::Started);
    assert_eq!(upgrade(&bob, &old).step, Step::NotAllowed);
    assert_eq!(group::state(&bob, &old).expect("it").members.len(), 3);

    let gone = alice.client().remove_group_member(&old, &carol_id);
    gone.expect("remove Carol");
    alice.kick();
    let new = upgraded(&mut [&mut alice, &mut bob], &old);
    let state = group::state(&bob, &new).expect("the new group");
    assert_eq!((state.name.as_str(), state.persons.len()), ("Birds", 2));
    say(&alice, &mut bob, &new, "Alice after");
    say(&bob, &mut alice, &new, "Bob after");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn the_tablet_upgrades_a_group_that_a_lost_phone_owned_and_leaves_the_phone_behind() {
    let world = World::start();
    let mut phone = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut phone, &mut bob);
    let old = group::create(&mut phone, &mut [&mut bob], &world.relay_url());
    for peer in [&phone, &bob] {
        let on = peer.client().read_linked_devices();
        on.expect("read linked devices");
    }
    let mut tablet = reading(&world, "Alice's tablet");
    tablet.go_online();
    link(&mut phone, &mut tablet);
    run_until(
        "tablet as an admin",
        &mut [&mut phone, &mut tablet, &mut bob],
        |peers| {
            peers.iter().all(|peer| {
                group::state(peer, &old)
                    .is_some_and(|state| state.admins.len() == 2 && !state.change_pending)
            })
        },
    );
    say(&bob, &mut tablet, &old, "Bob before");

    let lost = phone.client().member_id();
    let unlinked = tablet.client().unlink_device(&lost, &[]).expect("unlink");
    assert_eq!(unlinked.still_in_groups, std::slice::from_ref(&old));
    tablet.kick();
    assert_eq!(upgrade(&tablet, &old).step, Step::Ready);
    start(&tablet, &old, &world);
    let new = upgraded(&mut [&mut tablet, &mut bob], &old);
    assert_eq!(upgrade(&bob, &old).only_here, [phone.member_id()]);

    say(&bob, &mut tablet, &new, "after the loss");
    group::rename(&tablet, &new, "Owls");
    group::settled(&[&bob], &new, "the new name", |state| state.name == "Owls");
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(heard(&mut phone, "after the loss"), 0);
    assert!(group::state(&phone, &new).is_none());
}
