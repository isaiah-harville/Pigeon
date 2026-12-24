// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Devices of people without accounts, linked with a code, over a real relay
//! (ADR 0023).

use std::time::{Duration, Instant};

use pigeon_client::client::LinkStep;
use pigeon_client::event::{EventBody, OwnAction, PersonEvent};
use pigeon_core::{MemberId, PersonId};
use pigeon_e2e::group::{self, created, is_text};
use pigeon_e2e::scenario::{is_message, pair};
use pigeon_e2e::{Peer, World};

/// Linking takes about eight envelopes in turn, and each waits up to 30 seconds.
const LINK_DEADLINE: Duration = Duration::from_secs(240);

/// Lets every peer work until `done` holds.
fn run_until(what: &str, peers: &mut [&mut Peer], done: impl Fn(&[&mut Peer]) -> bool) {
    let started = Instant::now();
    loop {
        for peer in peers.iter_mut() {
            peer.recorded();
        }
        if done(peers) {
            return;
        }
        assert!(started.elapsed() < LINK_DEADLINE, "no {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn reading(world: &World, name: &str) -> Peer {
    let peer = world.peer(name);
    peer.client()
        .read_linked_devices()
        .expect("read linked devices");
    peer
}

fn step(peer: &Peer) -> Option<LinkStep> {
    let pending = peer.client().pending_link().expect("pending link");
    pending.map(|pending| pending.step)
}

fn linked(peer: &Peer) -> Vec<MemberId> {
    let devices = peer.client().linked_devices().expect("linked devices");
    devices.into_iter().map(|device| device.device).collect()
}

fn link(old: &mut Peer, new: &mut Peer) {
    let offer = new.client().offer_link().expect("offer");
    new.kick();
    old.client().scan_link(&offer.text).expect("scan");
    old.kick();
    type_code(old, new);
    confirm(old, new);
}

/// As when the device the user has has no camera.
fn link_by_scanning_the_old_one(old: &mut Peer, new: &mut Peer) {
    let offer = old.client().offer_link_as_existing().expect("offer");
    old.kick();
    new.client().scan_link_as_new(&offer.text).expect("scan");
    new.kick();
    type_code(new, old);
    confirm(old, new);
}

fn type_code(scanner: &mut Peer, scanned: &mut Peer) {
    run_until("code", &mut [scanner, scanned], |peers| {
        matches!(step(peers[0]), Some(LinkStep::ShowCode(_)))
            && step(peers[1]) == Some(LinkStep::EnterCode)
    });
    let Some(LinkStep::ShowCode(code)) = step(scanner) else {
        panic!("the code went away");
    };
    scanned.client().enter_link_code(&code).expect("the code");
    scanned.kick();
}

fn confirm(old: &mut Peer, new: &mut Peer) {
    run_until("prompt", &mut [old, new], |peers| {
        step(peers[0]) == Some(LinkStep::Confirm)
    });
    let device = new.client().member_id();
    old.client().confirm_link(&device).expect("confirm");
    old.kick();
    run_until("linked device", &mut [old, new], |peers| {
        linked(peers[1]).contains(&device) && !peers[1].client().contacts().is_empty()
    });
}

fn is_copy(text: &str) -> impl Fn(&EventBody) -> bool {
    let text = text.to_owned();
    move |body| {
        matches!(body, EventBody::Person(PersonEvent::OwnDevice {
            action: OwnAction::Message { text: said, .. }, ..
        }) if *said == text)
    }
}

/// How often the host of `peer` recorded `text`, from anyone, in any chat.
fn heard(peer: &mut Peer, text: &str) -> usize {
    let events = peer.recorded().iter();
    let texts = events.filter(|event| {
        matches!(&event.body,
            EventBody::Message { text: said, .. } | EventBody::GroupMessage { text: said, .. }
                if said == text)
            || is_copy(text)(&event.body)
    });
    texts.count()
}

fn found(owner: &mut Peer, members: &[&str], world: &World) -> String {
    let coordinator = owner.coordinator_key(&world.relay_url());
    let contacts: Vec<_> = members.iter().map(|name| owner.contact(name)).collect();
    owner
        .client()
        .create_group("Birds", &contacts, &world.relay_url(), coordinator)
        .expect("create a group");
    owner.kick();
    owner.expect("its group", |body| {
        matches!(body, EventBody::GroupCreated { .. })
    });
    created(owner).pop().expect("the group")
}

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
