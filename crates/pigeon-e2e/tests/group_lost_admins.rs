// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A group whose only admin lost their only phone, over a real group relay.

use pigeon_client::client::Client;
use pigeon_client::event::{EventBody, GroupChange, GroupDeviceChange};
use pigeon_e2e::group::{self, is_text};
use pigeon_e2e::people::{device_change, found, has_devices, introduce};
use pigeon_e2e::person::{add, device, give, pin, signed_list};
use pigeon_e2e::{Peer, World};

struct Lost {
    group: String,
    phone: Peer,
    bob: Peer,
    carol: Peer,
    next: Peer,
    list: Vec<u8>,
}

/// Alice made the group on a phone that is gone. Her next one knows the
/// others, and `list` names it alone.
fn lost(world: &World) -> Lost {
    let mut phone = device(world, "Alice's phone", "alice");
    let mut bob = device(world, "Bob", "bob");
    let mut carol = device(world, "Carol", "carol");
    introduce(&mut [
        ("alice", vec![&mut phone]),
        ("bob", vec![&mut bob]),
        ("carol", vec![&mut carol]),
    ]);
    let group = found(world, &mut phone, &mut [&mut bob, &mut carol]);
    let all = [&phone, &bob, &carol];
    has_devices(&all, &group, &all, "three people joined");
    phone.go_offline();

    let next = device(world, "Alice's next phone", "alice");
    for (name, peer) in [("bob", &bob), ("carol", &carol)] {
        give(&signed_list(name, 1, &[(peer, 1)]), &[&next]);
        add(&next, name);
    }
    let list = signed_list("alice", 2, &[(&next, 2)]);
    Lost {
        group,
        phone,
        bob,
        carol,
        next,
        list,
    }
}

fn is_moving(client: &Client) -> bool {
    let groups = client.groups().expect("groups");
    groups.iter().any(|group| group.change_pending)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn the_only_admins_next_phone_takes_over_and_nothing_written_meanwhile_is_lost() {
    let world = World::start();
    let mut lost = lost(&world);
    let group = lost.group.clone();
    lost.carol.go_offline();
    group::send(&lost.carol, &group, "written on a train");
    group::send(&lost.bob, &group, "before the move");
    give(&lost.list, &[&lost.bob, &lost.next]);
    lost.bob.wait_until("the lost phone to be out", |client| {
        let groups = client.groups().expect("groups");
        groups.iter().any(|group| group.members.len() == 2)
    });

    // The old mailbox still takes what the lost phone sends.
    let sent = group::send(&lost.phone, &group, "from the lost phone");
    lost.phone.go_online();
    lost.phone.expect(
        "its message to be stored",
        |body| matches!(body, EventBody::Sent { message_id } if *message_id == sent),
    );
    lost.carol.go_online();

    let left = [&lost.bob, &lost.carol, &lost.next];
    has_devices(&left, &group, &left, "the next phone joined");
    for member in left {
        let state = group::state(member, &group).expect("the group");
        assert_eq!(state.admins, [lost.next.member_id()]);
    }
    let (bob, carol) = (lost.bob.member_id(), lost.carol.member_id());
    lost.carol
        .expect("Bob's message", |b| is_text(b, &bob, "before the move"));
    lost.bob.expect("Carol's message", |b| {
        is_text(b, &carol, "written on a train")
    });
    for peer in [&mut lost.bob, &mut lost.carol] {
        let removed = device_change("alice", &lost.phone, GroupDeviceChange::Removed);
        peer.expect("the notice of the lost phone", removed);
        let joined = device_change("alice", &lost.next, GroupDeviceChange::Joined);
        peer.expect("the notice of the next phone", joined);
    }

    group::rename(&lost.next, &group, "Finches");
    lost.next.kick();
    lost.carol.expect("the rename", |body| {
        matches!(body, EventBody::GroupChanged { change: GroupChange::Renamed { name }, .. }
            if name == "Finches")
    });
    lost.bob.expect("the warning about the lost phone", |body| {
        matches!(body, EventBody::GroupSecurityWarning { code: 4, .. })
    });
    let phone = lost.phone.member_id();
    let shown = group::copies(&mut lost.bob, &phone, "from the lost phone");
    assert_eq!(shown, 0);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_moves_from_its_lost_admin_through_crashes_and_a_relay_restart() {
    let mut world = World::start();
    let mut lost = lost(&world);
    let group = lost.group.clone();
    world.relay.kill();
    give(&lost.list, &[&lost.bob, &lost.next]);
    lost.bob.wait_until("the move to be waiting", is_moving);
    lost.bob.crash();
    world.relay.resume();
    lost.bob.reopen();
    pin(&lost.bob);
    let state = group::state(&lost.bob, &group).expect("the group");
    assert!(state.change_pending, "the move survives the crash");
    lost.bob.go_online();
    std::thread::sleep(std::time::Duration::from_millis(300));
    lost.bob.crash();
    world.relay.restart();
    lost.bob.reopen();
    pin(&lost.bob);
    lost.bob.go_online();
    let left = [&lost.bob, &lost.carol, &lost.next];
    has_devices(&left, &group, &left, "the next phone joined");
    group::send(&lost.next, &group, "all is well");
    let next = lost.next.member_id();
    for peer in [&mut lost.bob, &mut lost.carol] {
        peer.expect("the message", |b| is_text(b, &next, "all is well"));
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn members_who_all_take_the_lost_phone_out_at_once_agree() {
    let mut world = World::start();
    let mut lost = lost(&world);
    let group = lost.group.clone();
    world.relay.kill();
    give(&lost.list, &[&lost.bob, &lost.carol, &lost.next]);
    for member in [&lost.bob, &lost.carol] {
        member.wait_until("the move to be waiting", is_moving);
    }
    world.relay.resume();
    let left = [&lost.bob, &lost.carol, &lost.next];
    has_devices(&left, &group, &left, "the next phone joined");
    group::send(&lost.carol, &group, "still here");
    let carol = lost.carol.member_id();
    for peer in [&mut lost.bob, &mut lost.next] {
        peer.expect("the message", |b| is_text(b, &carol, "still here"));
    }
}
