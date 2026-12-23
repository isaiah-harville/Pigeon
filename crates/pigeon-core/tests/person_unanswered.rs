// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Listed devices that have not answered yet, and lists that name a device or
//! a mailbox that is someone else's.

mod common;

use common::chat::*;
use common::checkpoint;
use common::devices::*;
use common::directory::*;
use pigeon_core::{ClientCommand, Error, wire_proto as proto};
use prost::Message;

const ALICE: u8 = 1;
const BOB: u8 = 3;
const TABLET: u8 = 4;
const EVE: u8 = 5;
const DAY_MS: i64 = 24 * 3600 * 1000;

fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&[("alice", &[ALICE]), ("bob", &[BOB, TABLET])]);
    devices.add(&[ALICE], "bob");
    devices.add(&[BOB, TABLET], "alice");
    devices.unreachable.insert(TABLET);
    devices
}

fn send(devices: &mut Devices, range: std::ops::Range<usize>) {
    for n in range {
        let id = format!("m{n}");
        devices.send(ALICE, "bob", &id, &id).unwrap();
        devices.settle();
    }
}

fn announce_card(devices: &mut Devices, id: &str) {
    let card = device(ALICE, 1).card.encode();
    devices
        .run(ALICE, |_| {
            ClientCommand::send_direct_contact_card_update(id, member(TABLET), card, 5)
        })
        .unwrap();
}

/// Alice's relay took the KeyPackage and the tablet never collects it.
fn lose_what_is_on_its_way(devices: &mut Devices) {
    let lost: Vec<_> = checkpoint(devices.client(ALICE))
        .pending_outbound
        .into_iter()
        .map(|item| item.item_id)
        .collect();
    assert_eq!(lost.len(), 1);
    devices
        .run(ALICE, |id| {
            ClientCommand::acknowledge_effects(id, lost, vec![])
        })
        .unwrap();
}

fn give_list(devices: &mut Devices, list: Vec<u8>, now_ms: i64) -> usize {
    devices
        .run(ALICE, |id| {
            ClientCommand::apply_device_list(id, list, None, now_ms)
        })
        .unwrap()
        .outbound
        .len()
}

#[test]
fn a_card_update_between_waiting_messages_holds_up_none_of_them() {
    let mut devices = alice_and_bob();
    send(&mut devices, 0..2);
    announce_card(&mut devices, "moved");
    send(&mut devices, 2..4);

    devices.unreachable.clear();
    devices.settle();
    assert_eq!(
        devices.texts(TABLET),
        from_them(&["m0", "m1", "m2", "m3"]),
        "{:?}",
        devices.refused
    );
    assert_eq!(devices.state_of(ALICE, TABLET).waiting, 0);
}

#[test]
fn many_waiting_messages_leave_room_to_announce_a_card() {
    let mut devices = alice_and_bob();
    send(&mut devices, 0..300);
    announce_card(&mut devices, "moved");
    assert_eq!(devices.state_of(ALICE, TABLET).waiting, 301);
}

#[test]
fn a_device_that_lost_the_key_package_is_asked_again_after_a_week() {
    let mut devices = alice_and_bob();
    let list = || signed("bob", 1, &[(BOB, 1), (TABLET, 1)]);
    send(&mut devices, 0..1);
    assert_eq!(give_list(&mut devices, list(), DAY_MS), 0);
    lose_what_is_on_its_way(&mut devices);
    assert_eq!(give_list(&mut devices, list(), 7 * DAY_MS), 0);
    assert_eq!(give_list(&mut devices, list(), 8 * DAY_MS), 1);
    assert_eq!(give_list(&mut devices, list(), 9 * DAY_MS), 0);

    devices.unreachable.clear();
    devices.settle();
    assert_eq!(devices.texts(TABLET), from_them(&["m0"]));
}

#[test]
fn a_device_that_changed_relays_before_it_answered_is_asked_there() {
    let mut devices = alice_and_bob();
    send(&mut devices, 0..1);
    lose_what_is_on_its_way(&mut devices);
    let mut body = body_of(&signed("bob", 2, &[(BOB, 1), (TABLET, 1)]));
    for listed in &mut body.devices {
        let mut card = proto::ContactCard::decode(listed.contact_card.as_slice()).unwrap();
        card.relay_urls = vec!["wss://other.example/ws".into()];
        listed.contact_card = card.encode_to_vec();
    }
    let moved = sign_body(&body.encode_to_vec(), b"pigeon.device-list.v1", &key());
    assert_eq!(give_list(&mut devices, moved, DAY_MS), 1);

    devices.unreachable.clear();
    devices.settle();
    assert_eq!(devices.texts(TABLET), from_them(&["m0"]));
}

#[test]
fn a_contact_that_named_no_account_shows_nothing_meant_for_who_lists_it() {
    let mut devices = Devices::of(&[("alice", &[ALICE]), ("bob", &[BOB]), ("eve", &[EVE, BOB])]);
    devices.add(&[ALICE], "bob");
    devices.add(&[BOB, EVE], "alice");
    devices.send(ALICE, "bob", "m1", "for Bob").unwrap();
    devices.settle();
    assert_eq!(devices.texts(BOB), from_them(&["for Bob"]));

    let mut state = checkpoint(devices.client(ALICE));
    let bob = &mut state.pairwise_contacts[0];
    (bob.claimed_account, bob.joined) = (None, false);
    bob.opened_for.clear();
    let mut client = launched(state, ALICE);
    client.pin_directory(pinned());
    *devices.client(ALICE) = client;
    devices.add(&[ALICE], "eve");
    devices.send(ALICE, "eve", "m2", "for Eve").unwrap();
    devices.settle();

    assert!(devices.texts(BOB).is_empty());
    assert!(matches!(
        devices.refused[..],
        [(BOB, Error::InvalidSignature)]
    ));
    assert_eq!(devices.texts(EVE), from_them(&["for Eve"]));
}

#[test]
fn a_list_that_claims_a_contacts_mailbox_touches_nothing_on_its_way_there() {
    let mut devices = Devices::of(&[("alice", &[ALICE]), ("bob", &[BOB]), ("eve", &[EVE])]);
    devices.add(&[ALICE], "bob");
    devices.add(&[ALICE], "eve");
    devices.unreachable.insert(BOB);
    devices.send(ALICE, "bob", "m1", "for Bob").unwrap();

    let list = |version, devices: &[(u8, u64)]| {
        let mut body = body_of(&signed("eve", version, devices));
        for listed in &mut body.devices {
            let mut card = proto::ContactCard::decode(listed.contact_card.as_slice()).unwrap();
            card.mailbox_address = device(BOB, 1).card.mailbox_address().to_vec();
            listed.contact_card = card.encode_to_vec();
        }
        sign_body(&body.encode_to_vec(), b"pigeon.device-list.v1", &key())
    };
    devices.publish(&list(2, &[(EVE, 1)]));
    devices.send(ALICE, "eve", "m2", "for Eve").unwrap();
    devices.publish(&list(3, &[(TABLET, 3)]));

    devices.unreachable.clear();
    devices.settle();
    devices.add(&[BOB], "alice");
    assert_eq!(devices.texts(BOB), from_them(&["for Bob"]));
}
