// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the user decides about someone while the host has yet to read what
//! that person's devices sent.

use super::devices::*;
use super::*;
use crate::event::{OwnAction, PersonEvent};

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;

/// Hands `to` what `from` has for it, without reading any event there.
fn hand_over(devices: &mut Devices, from: usize, to: usize) {
    let mailbox = devices.at(to).mailbox_address();
    for deposit in devices.at(from).pending_deposits().unwrap() {
        if deposit.recipient == mailbox {
            let received = devices.at(to).receive(&decode(&deposit));
            assert_eq!(received.disposition(), Disposition::Consumed);
            devices.at(from).deposit_confirmed(&deposit.item_id);
        }
    }
}

/// Alice's phone knows Bob's phone. His tablet just wrote for the first time,
/// and Alice's host has not read that.
fn unread_from_the_tablet() -> Devices {
    let mut devices = Devices::of(&["alice", "bob", "bob"]);
    devices.at(PHONE).add_person(&person("bob")).unwrap();
    devices.at(BOB).add_person(&person("alice")).unwrap();
    devices.settle();
    devices.unreachable.insert(PHONE);
    devices
        .at(TABLET)
        .send_text(&person("alice"), "from the tablet")
        .unwrap();
    hand_over(&mut devices, TABLET, PHONE);
    devices
}

fn nothing_unread(client: &mut Client) {
    let unread = client.next_event().unwrap();
    assert!(unread.is_none(), "{:?}", unread.map(|event| event.body));
}

#[test]
fn blocking_a_person_drops_what_a_device_the_host_never_met_sent() {
    let mut devices = unread_from_the_tablet();
    let phone = devices.at(PHONE);
    phone.block_person(&person("bob"), "Bob").unwrap();
    nothing_unread(phone);
    assert!(phone.contacts().is_empty());
}

#[test]
fn removing_a_person_drops_what_a_device_the_host_never_met_sent() {
    let mut devices = unread_from_the_tablet();
    let phone = devices.at(PHONE);
    phone.remove_person(&person("bob")).unwrap();
    nothing_unread(phone);
    assert!(phone.contacts().is_empty());
}

/// Alice and Bob swapped cards before either had an account. Bob's phone has
/// since written with its account, which Alice's host has not read.
fn account_not_read_yet() -> Devices {
    let mut devices = Devices::unsigned(&["alice", "bob", "bob"]);
    let bob_card = card::qr_payload(&devices.at(BOB).card().unwrap());
    let alice_card = card::qr_payload(&devices.at(PHONE).card().unwrap());
    devices.at(PHONE).add_contact(&bob_card, true).unwrap();
    let alice = devices.at(BOB).add_contact(&alice_card, true).unwrap();
    devices.at(BOB).send_text(&alice, "before").unwrap();
    devices.settle();
    devices.sign_in();
    devices.at(BOB).send_text(&alice, "after").unwrap();
    hand_over(&mut devices, BOB, PHONE);
    assert!(devices.at(PHONE).contacts()[0].account.is_none());
    devices
}

#[test]
fn blocking_a_device_blocks_the_person_before_the_host_reads_whose_it_is() {
    let mut devices = account_not_read_yet();
    let phone = devices.at(PHONE);
    let bob = phone.contacts()[0].clone();
    phone.block(&bob).unwrap();
    nothing_unread(phone);
    assert_eq!(phone.blocked()[0].account, Some((&account("bob")).into()));

    devices.at(TABLET).add_person(&person("alice")).unwrap();
    devices
        .at(TABLET)
        .send_text(&person("alice"), "still me")
        .unwrap();
    hand_over(&mut devices, TABLET, PHONE);
    nothing_unread(devices.at(PHONE));
}

#[test]
fn removing_a_device_removes_the_person_before_the_host_reads_whose_it_is() {
    let mut devices = account_not_read_yet();
    let phone = devices.at(PHONE);
    let bob = phone.contacts()[0].clone();
    phone.remove_contact(&bob).unwrap();
    nothing_unread(phone);
    assert!(phone.send_text(&person("bob"), "gone").is_err());
}

#[test]
fn everything_for_an_own_device_goes_out_on_the_connection_apart() {
    let mut devices = Devices::of(&["alice", "alice", "bob"]);
    let mailboxes = [0, 1].map(|index| devices.at(index).mailbox_address());
    let mut seen = 0;
    devices.at(0).add_person(&person("bob")).unwrap();
    for _ in 0..4 {
        for from in 0..3 {
            for deposit in devices.at(from).pending_deposits().unwrap() {
                let to_own = from < 2 && deposit.recipient == mailboxes[1 - from];
                assert_eq!(deposit.to_own_device, to_own, "from {from}");
                seen += usize::from(to_own);
            }
        }
        devices.at(0).send_text(&person("bob"), "more").unwrap();
        devices.settle();
    }
    assert!(seen > 0);
}

#[test]
fn an_acceptance_elsewhere_covers_the_person_this_device_had_asked() {
    let mut devices = Devices::unsigned(&["alice", "alice", "bob"]);
    let bob_card = card::qr_payload(&devices.at(2).card().unwrap());
    let asked = devices.at(1).add_contact(&bob_card, false).unwrap();
    assert_eq!(asked.relationship, Relationship::OutgoingRequest);
    devices.sign_in();
    devices.settle();
    devices.unreachable.insert(1);
    devices.at(2).add_person(&person("alice")).unwrap();
    devices.at(2).send_text(&person("alice"), "hi").unwrap();
    devices.settle();
    let request = devices.at(0).requests().next().unwrap().clone();
    devices.at(0).accept_request(&request).unwrap();
    devices.settle();
    for (from, to) in [(0, 1), (1, 0), (0, 1)] {
        hand_over(&mut devices, from, to);
    }

    let laptop = devices.at(1);
    let mut accepted = false;
    while let Some(event) = laptop.next_event().unwrap() {
        accepted |= matches!(
            event.body,
            EventBody::Person(PersonEvent::OwnDevice {
                action: OwnAction::Accepted { .. },
                ..
            })
        );
        laptop.ack(&event.id).unwrap();
    }
    assert!(accepted);
    laptop.send_text(&person("bob"), "me too").unwrap();
}
