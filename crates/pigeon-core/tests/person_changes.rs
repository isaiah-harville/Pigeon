// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Adding, blocking, and rejecting: what one device decides, and what the
//! others make of it (ADR 0018).

mod common;

use common::chat::*;
use common::devices::*;
use common::directory::*;
use common::{checkpoint, snapshot};
use pigeon_core::{
    ClientCommand, DirectoryError, Error, PinnedDirectory, SigningKeypair, wire_proto as proto,
};
use proto::app_event::Body;

const PHONE: u8 = 1;
const LAPTOP: u8 = 2;
const BOB: u8 = 3;
const GHOST: u8 = 4;

fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB])]);
    devices.add(&[PHONE, LAPTOP], "bob");
    devices.add(&[BOB], "alice");
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    devices.send(LAPTOP, "bob", "m2", "hello").unwrap();
    devices.settle();
    for seed in [PHONE, LAPTOP, BOB] {
        devices.events(seed);
    }
    devices
}

fn bytes(seed: u8) -> Vec<u8> {
    member(seed).as_bytes().to_vec()
}

fn receivers(devices: &mut Devices, seed: u8, name: &str) -> Vec<pigeon_core::MemberId> {
    let person = devices.client(seed).person(&person(name)).unwrap();
    person.unwrap().effective_devices()
}

#[test]
fn a_rejected_device_is_dropped_by_own_devices_and_contacts() {
    let mut devices = alice_and_bob();
    devices.join(GHOST, "alice");
    devices.give(GHOST, &signed("bob", 1, &[(BOB, 1)])).unwrap();
    devices.add(&[GHOST], "bob");
    devices.publish(&signed("alice", 2, &[(PHONE, 1), (LAPTOP, 1), (GHOST, 2)]));
    devices.send(BOB, "alice", "b1", "one").unwrap();
    devices.settle();
    assert_eq!(devices.texts(GHOST).len(), 1);
    devices.events(PHONE);

    devices
        .run(PHONE, |id| ClientCommand::reject_device(id, member(GHOST)))
        .unwrap();
    let own = changes(&devices.events(PHONE));
    assert_eq!(own[0].rejected, [bytes(GHOST)]);
    devices.settle();

    for seed in [PHONE, LAPTOP, BOB] {
        assert!(!receivers(&mut devices, seed, "alice").contains(&member(GHOST)));
    }
    let seen = changes(&devices.events(BOB));
    assert_eq!(seen.last().unwrap().rejected, [bytes(GHOST)]);
    devices.send(BOB, "alice", "b2", "two").unwrap();
    devices.settle();
    assert!(devices.texts(GHOST).is_empty());
    assert!(devices.texts(PHONE).iter().any(|(_, text)| text == "two"));
}

#[test]
fn a_newer_device_cannot_reject_an_older_one() {
    let mut devices = alice_and_bob();
    devices.join(GHOST, "alice");
    devices.publish(&signed("alice", 2, &[(PHONE, 1), (LAPTOP, 1), (GHOST, 2)]));
    devices.give(GHOST, &signed("bob", 1, &[(BOB, 1)])).unwrap();
    devices.add(&[GHOST], "bob");
    devices.send(GHOST, "bob", "g1", "hi").unwrap();
    devices.settle();

    let refused = devices.run(GHOST, |id| ClientCommand::reject_device(id, member(PHONE)));
    assert!(matches!(
        refused,
        Err(Error::Directory(DirectoryError::RejectionRefused))
    ));

    // One that says so anyway is passed over.
    let mut state = checkpoint(devices.client(GHOST));
    let own = state.own_account.clone().unwrap();
    let list = state
        .persons
        .iter_mut()
        .find(|person| {
            let id = pigeon_core::AccountName::new(DIRECTORY, &own.account).unwrap();
            pigeon_core::PersonId::Account(person.person_id.clone().try_into().unwrap())
                == id.person_id()
        })
        .unwrap();
    list.rejections = vec![proto::DeviceRejection {
        member_id: bytes(PHONE),
        rejected_by: bytes(GHOST),
    }];
    let mut lying = launched(state, GHOST);
    lying.pin_directory(pinned());
    *devices.client(GHOST) = lying;
    devices.events(GHOST);
    devices.settle();
    assert!(receivers(&mut devices, BOB, "alice").contains(&member(PHONE)));
}

#[test]
fn a_blocked_person_reaches_nobody_from_any_device_until_unblocked() {
    let mut devices = alice_and_bob();
    devices
        .run(PHONE, |id| {
            ClientCommand::remove_person(id, person("bob"), true)
        })
        .unwrap();
    assert!(
        !checkpoint(devices.client(PHONE))
            .pairwise_contacts
            .iter()
            .any(|contact| contact.member_id == bytes(BOB))
    );

    devices.send(BOB, "alice", "b1", "still there?").unwrap();
    devices.join(5, "bob");
    devices.publish(&signed("bob", 2, &[(BOB, 1), (5, 2)]));
    devices
        .give(5, &signed("alice", 1, &[(PHONE, 1), (LAPTOP, 1)]))
        .unwrap();
    devices.add(&[5], "alice");
    devices.send(5, "alice", "b2", "from a new phone").unwrap();
    devices.settle();
    assert!(devices.texts(PHONE).is_empty());
    let blocked = devices.run(PHONE, |id| ClientCommand::add_person(id, person("bob")));
    assert!(matches!(
        blocked,
        Err(Error::Directory(DirectoryError::Blocked))
    ));

    devices
        .run(PHONE, |id| ClientCommand::unblock_person(id, person("bob")))
        .unwrap();
    devices.add(&[PHONE], "bob");
    devices.send(PHONE, "bob", "m3", "sorry").unwrap();
    devices.settle();
    devices.send(BOB, "alice", "b3", "welcome back").unwrap();
    devices.settle();
    assert!(
        devices
            .texts(PHONE)
            .contains(&(String::new(), "welcome back".into()))
    );
}

#[test]
fn own_devices_hear_what_the_user_decided_and_nobody_else_can_say_it() {
    let mut devices = alice_and_bob();
    let decision = proto::ContactDecision {
        kind: proto::ContactDecisionKind::Blocked as i32,
        member_id: bytes(9),
        ..Default::default()
    };
    let told = decision.clone();
    devices
        .run(PHONE, |id| {
            ClientCommand::tell_own_devices(id, "note", told, vec![])
        })
        .unwrap();
    let items = snapshot(devices.client(PHONE)).pending_outbound;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].delivery(), proto::OutboundDelivery::Quiet);
    devices.settle();

    let heard: Vec<_> = devices
        .events(LAPTOP)
        .into_iter()
        .filter_map(|event| match event {
            Body::DeviceNoteReceived(note) => note.decision,
            _ => None,
        })
        .collect();
    assert_eq!(heard, [decision]);
    assert!(devices.events(BOB).is_empty());
}

#[test]
fn a_new_list_travels_once_in_each_chat() {
    let mut devices = alice_and_bob();
    devices
        .give(PHONE, &signed("alice", 2, &[(PHONE, 1)]))
        .unwrap();
    devices.send(PHONE, "bob", "m3", "now one device").unwrap();
    devices.settle();

    assert_eq!(receivers(&mut devices, BOB, "alice"), [member(PHONE)]);
    let change = &changes(&devices.events(BOB))[0];
    assert_eq!(change.removed, [bytes(LAPTOP)]);

    let size = |devices: &mut Devices, id: &str| {
        devices.send(PHONE, "bob", id, "short").unwrap();
        let len = snapshot(devices.client(PHONE)).pending_outbound[0]
            .payload
            .len();
        devices.settle();
        len
    };
    let without = size(&mut devices, "m4");
    devices
        .give(PHONE, &signed("alice", 3, &[(PHONE, 1), (LAPTOP, 1)]))
        .unwrap();
    assert!(size(&mut devices, "m5") > without, "with the list");
    assert_eq!(size(&mut devices, "m6"), without);
}

#[test]
fn a_device_that_the_list_drops_learns_it_and_a_replaced_person_is_called_out() {
    let mut devices = alice_and_bob();
    devices.publish(&signed("alice", 2, &[(LAPTOP, 1)]));
    assert!(changes(&devices.events(PHONE))[0].this_device_removed);

    devices.publish(&signed("bob", 2, &[(9, 2)]));
    let change = &changes(&devices.events(LAPTOP))[1];
    assert!(change.all_replaced);
    assert_eq!(change.added, [bytes(9)]);
}

#[test]
fn a_peer_that_quotes_a_newer_list_makes_the_host_fetch_it_once() {
    let mut devices = alice_and_bob();
    devices
        .give(BOB, &signed("alice", 7, &[(PHONE, 1), (LAPTOP, 1)]))
        .unwrap();
    for id in ["b1", "b2"] {
        devices.send(BOB, "alice", id, "hi").unwrap();
        devices.settle();
    }
    let wanted: Vec<_> = devices
        .events(PHONE)
        .into_iter()
        .filter_map(|event| match event {
            Body::DeviceListWanted(wanted) => Some(wanted.version),
            _ => None,
        })
        .collect();
    assert_eq!(wanted, [7]);
}

/// Alice's phone after the directory's key was stolen and a new one pinned.
fn after_theft(devices: &mut Devices) -> SigningKeypair {
    let thief = signed("bob", u64::MAX, &[(BOB, 1), (GHOST, 2)]);
    devices.give(PHONE, &thief).unwrap();
    let next = SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED);
    let directory = PinnedDirectory::new(DIRECTORY, vec![next.public_key()]).unwrap();
    devices.client(PHONE).pin_directory(directory);
    next
}

#[test]
fn a_list_under_a_new_key_replaces_any_version_the_stolen_key_signed() {
    let mut devices = alice_and_bob();
    let next = after_theft(&mut devices);
    assert_eq!(
        devices.client(PHONE).list_refreshed_at_ms(&account("bob")),
        None,
        "the host fetches a list before the next message"
    );

    let list = list("bob", 3, &[(BOB, 1), (5, 3)]).sign(&next).encode();
    devices.give(PHONE, &list).unwrap();
    assert_eq!(
        receivers(&mut devices, PHONE, "bob"),
        [member(BOB), member(5)]
    );

    let older = self::list("bob", 2, &[(GHOST, 1)]).sign(&next).encode();
    assert!(matches!(
        devices.give(PHONE, &older),
        Err(Error::Directory(DirectoryError::Older { .. }))
    ));
    let stolen = signed("bob", u64::MAX, &[(GHOST, 1)]);
    assert!(matches!(
        devices.give(PHONE, &stolen),
        Err(Error::Directory(DirectoryError::Untrusted))
    ));
}
