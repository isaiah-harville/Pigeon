// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Groups that hold a released client, which reads only policy version 4, next
//! to clients that can keep people's devices.

use pigeon_client::directory::conversation_id;
use pigeon_client::event::EventBody;
use pigeon_e2e::group::{self, is_text, joined};
use pigeon_e2e::person::{add, device, give, person, signed_list};
use pigeon_e2e::{Peer, ReleasedPeer, World};

/// Alice and Bob, each with an account and one device, and Carol on a released
/// client. Alice has a chat with both.
fn alice_bob_and_carol(world: &World) -> (Peer, Peer, ReleasedPeer) {
    let mut alice = device(world, "Alice", "alice");
    let mut bob = device(world, "Bob", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&alice, &bob]);
    give(&signed_list("bob", 1, &[(&bob, 1)]), &[&alice, &bob]);
    add(&alice, "bob");
    add(&bob, "alice");
    alice
        .client()
        .send_text(&person("bob"), "first")
        .expect("send");
    alice.kick();
    let from = conversation_id(&person("alice"));
    bob.expect("Alice's first message", |body| {
        matches!(body, EventBody::Message { from: sender, .. } if sender.conversation_id == from)
    });
    alice.expect("the receipt", |body| {
        matches!(body, EventBody::Delivered { .. })
    });

    let mut carol = world.released_peer("Carol");
    alice.add(carol.card(), true);
    carol.add(&alice.card());
    alice.send("Carol", "hello, Carol");
    carol.expect("hello, Carol");
    alice.expect(
        "Carol's receipt",
        |body| matches!(body, EventBody::Delivered { to, .. } if to.name == "Carol"),
    );
    (alice, bob, carol)
}

fn group_of(alice: &mut Peer, others: &[&str], world: &World) {
    let contacts: Vec<_> = {
        let client = alice.client();
        let contacts = client.contacts().iter();
        contacts
            .filter(|contact| others.contains(&contact.member_id.as_str()))
            .cloned()
            .collect()
    };
    assert_eq!(contacts.len(), others.len());
    let coordinator = alice.coordinator_key(&world.relay_url());
    alice
        .client()
        .create_group("Birds", &contacts, &world.relay_url(), coordinator)
        .expect("create a group");
    alice.kick();
}

#[test]
#[ignore = "needs a built pigeon-relay, the released peer, and uv; run scripts/e2e.sh"]
fn a_group_with_a_released_client_keeps_working_when_a_member_gets_another_device() {
    let world = World::start();
    let (mut alice, mut bob, mut carol) = alice_bob_and_carol(&world);
    group_of(&mut alice, &[&bob.member_id(), carol.member_id()], &world);
    let group = joined(&mut alice, &mut [&mut bob]);
    carol.joined(&group);
    for peer in [&alice, &bob] {
        let state = group::state(peer, &group).expect("the group");
        assert_eq!((state.persons.len(), state.members.len()), (0, 3));
    }
    everyone_writes(&mut alice, &mut bob, &mut carol, &group, "before");

    let laptop = device(&world, "Alice's laptop", "alice");
    let list = signed_list("alice", 2, &[(&alice, 1), (&laptop, 2)]);
    give(&list, &[&alice, &bob, &laptop]);
    group::rename(&alice, &group, "Finches");
    alice.kick();
    everyone_writes(&mut alice, &mut bob, &mut carol, &group, "after");
    for peer in [&alice, &bob] {
        let state = group::state(peer, &group).expect("the group");
        assert_eq!((state.persons.len(), state.members.len()), (0, 3));
        assert_eq!(state.name, "Finches");
    }
}

#[test]
#[ignore = "needs a built pigeon-relay, the released peer, and uv; run scripts/e2e.sh"]
fn a_group_of_persons_refuses_a_released_client_and_goes_on() {
    let world = World::start();
    let (mut alice, mut bob, carol) = alice_bob_and_carol(&world);
    group_of(&mut alice, &[&bob.member_id()], &world);
    let group = joined(&mut alice, &mut [&mut bob]);
    let contact = alice.contact("Carol");
    alice
        .client()
        .add_group_member(&group, &contact)
        .expect("ask Carol to join");
    alice.kick();
    alice.expect("why Carol was not added", |body| {
        matches!(body, EventBody::GroupInviteeNotAdded { group_id, member, reason }
            if *group_id == group && member == carol.member_id() && !reason.is_empty())
    });
    let state = group::state(&bob, &group).expect("the group");
    assert_eq!((state.persons.len(), state.members.len()), (2, 2));
    group::send(&alice, &group, "still here");
    let alice_id = alice.member_id();
    bob.expect("Alice's message", |b| is_text(b, &alice_id, "still here"));
}

fn everyone_writes(
    alice: &mut Peer,
    bob: &mut Peer,
    carol: &mut ReleasedPeer,
    group: &str,
    when: &str,
) {
    let texts = ["Alice", "Bob", "Carol"].map(|name| format!("{name} {when}"));
    group::send(alice, group, &texts[0]);
    group::send(bob, group, &texts[1]);
    carol.send(group, &texts[2]);
    carol.expect(&texts[0]);
    carol.expect(&texts[1]);
    let (alice_id, bob_id) = (alice.member_id(), bob.member_id());
    alice.expect(&texts[1], |b| is_text(b, &bob_id, &texts[1]));
    alice.expect(&texts[2], |b| is_text(b, carol.member_id(), &texts[2]));
    bob.expect(&texts[0], |b| is_text(b, &alice_id, &texts[0]));
    bob.expect(&texts[2], |b| is_text(b, carol.member_id(), &texts[2]));
}
