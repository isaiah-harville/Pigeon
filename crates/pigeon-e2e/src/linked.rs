// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Devices of people without accounts, linked with a code.

use std::time::{Duration, Instant};

use pigeon_client::client::LinkStep;
use pigeon_client::event::{EventBody, OwnAction, PersonEvent};
use pigeon_core::MemberId;

use crate::group::created;
use crate::{Peer, World};

/// Linking takes about eight envelopes in turn, and each waits up to 30 seconds.
pub const LINK_DEADLINE: Duration = Duration::from_secs(240);

/// Lets every peer work until `done` holds.
pub fn run_until(what: &str, peers: &mut [&mut Peer], done: impl Fn(&[&mut Peer]) -> bool) {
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

pub fn reading(world: &World, name: &str) -> Peer {
    let peer = world.peer(name);
    peer.client()
        .read_linked_devices()
        .expect("read linked devices");
    peer
}

pub fn step(peer: &Peer) -> Option<LinkStep> {
    let pending = peer.client().pending_link().expect("pending link");
    pending.map(|pending| pending.step)
}

pub fn linked(peer: &Peer) -> Vec<MemberId> {
    let devices = peer.client().linked_devices().expect("linked devices");
    devices.into_iter().map(|device| device.device).collect()
}

pub fn link(old: &mut Peer, new: &mut Peer) {
    agree(old, new);
    confirm(old, new);
}

/// Up to the prompt on `old`.
pub fn agree(old: &mut Peer, new: &mut Peer) {
    let offer = new.client().offer_link().expect("offer");
    new.kick();
    old.client().scan_link(&offer.text).expect("scan");
    old.kick();
    type_code(old, new);
    await_prompt(old, new);
}

/// As when the device the user has has no camera.
pub fn link_by_scanning_the_old_one(old: &mut Peer, new: &mut Peer) {
    let offer = old.client().offer_link_as_existing().expect("offer");
    old.kick();
    new.client().scan_link_as_new(&offer.text).expect("scan");
    new.kick();
    type_code(new, old);
    await_prompt(old, new);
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

fn await_prompt(old: &mut Peer, new: &mut Peer) {
    run_until("prompt", &mut [old, new], |peers| {
        step(peers[0]) == Some(LinkStep::Confirm)
    });
}

fn confirm(old: &mut Peer, new: &mut Peer) {
    let device = new.client().member_id();
    old.client().confirm_link(&device).expect("confirm");
    old.kick();
    run_until("linked device", &mut [old, new], |peers| {
        linked(peers[1]).contains(&device) && !peers[1].client().contacts().is_empty()
    });
}

pub fn is_copy(text: &str) -> impl Fn(&EventBody) -> bool {
    let text = text.to_owned();
    move |body| {
        matches!(body, EventBody::Person(PersonEvent::OwnDevice {
            action: OwnAction::Message { text: said, .. }, ..
        }) if *said == text)
    }
}

/// How often the host of `peer` recorded `text`, from anyone, in any chat.
pub fn heard(peer: &mut Peer, text: &str) -> usize {
    let events = peer.recorded().iter();
    let texts = events.filter(|event| {
        matches!(&event.body,
            EventBody::Message { text: said, .. } | EventBody::GroupMessage { text: said, .. }
                if said == text)
            || is_copy(text)(&event.body)
    });
    texts.count()
}

pub fn found(owner: &mut Peer, members: &[&str], world: &World) -> String {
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
