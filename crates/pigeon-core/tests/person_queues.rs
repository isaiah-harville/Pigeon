// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A device that cannot be reached holds up nobody. What waits for it is kept
//! once for all such devices, and what does not fit shows as a gap.

mod common;

use common::chat::*;
use common::devices::*;
use common::{checkpoint, snapshot};
use pigeon_core::{ClientCommand, Error, wire_proto as proto};
use proto::app_event::Body;

const ALICE: u8 = 1;
const LAPTOP: u8 = 2;
const BOB: u8 = 3;
const DEAD: u8 = 4;
const MAX_WAITING: usize = 2048;

fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&[("alice", &[ALICE]), ("bob", &[BOB, DEAD])]);
    devices.add(&[ALICE], "bob");
    devices.add(&[BOB, DEAD], "alice");
    devices
}

fn numbered(range: std::ops::Range<usize>) -> Vec<(String, String)> {
    range.map(|n| (String::new(), format!("m{n}"))).collect()
}

fn send_numbered(devices: &mut Devices, range: std::ops::Range<usize>) {
    for n in range {
        let id = format!("m{n}");
        devices.send(ALICE, "bob", &id, &id).unwrap();
        devices.settle();
    }
}

#[test]
fn a_device_whose_relay_is_down_gets_everything_in_order_when_it_returns() {
    let mut devices = alice_and_bob();
    send_numbered(&mut devices, 0..1);
    devices.unreachable.insert(DEAD);
    send_numbered(&mut devices, 1..60);

    assert_eq!(devices.texts(BOB), numbered(0..60));
    let state = devices.state_of(ALICE, DEAD);
    assert_eq!((state.waiting, state.missed_messages), (27, 0));
    assert_eq!(snapshot(devices.client(ALICE)).pending_outbound.len(), 32);

    devices.unreachable.clear();
    devices.settle();
    assert_eq!(devices.texts(DEAD), numbered(0..60));
    assert!(
        checkpoint(devices.client(ALICE))
            .waiting_payloads
            .is_empty()
    );
}

#[test]
fn a_listed_device_that_never_answers_takes_one_key_package_and_no_message_twice() {
    let mut devices = Devices::of(&[("alice", &[ALICE, LAPTOP]), ("bob", &[BOB, DEAD])]);
    devices.add(&[ALICE], "bob");
    devices.add(&[BOB], "alice");
    devices.unreachable.extend([DEAD, LAPTOP]);
    send_numbered(&mut devices, 0..50);

    let state = checkpoint(devices.client(ALICE));
    assert_eq!(state.pending_outbound.len(), 2, "one KeyPackage for each");
    assert_eq!(state.waiting_payloads.len(), 50, "shared by both devices");
    assert_eq!(devices.texts(BOB), numbered(0..50));

    devices.unreachable.clear();
    devices.settle();
    devices.add(&[DEAD], "alice");
    assert_eq!(devices.texts(DEAD), numbered(0..50));
    assert_eq!(devices.texts(LAPTOP).len(), 50);
}

/// Alice's state with a queue for the dead device that is one short of full.
fn nearly_full(devices: &mut Devices) {
    devices.unreachable.insert(DEAD);
    send_numbered(devices, 0..1);
    let mut state = checkpoint(devices.client(ALICE));
    let queued = &mut state
        .pairwise_contacts
        .iter_mut()
        .find(|contact| contact.member_id == member(DEAD).as_bytes())
        .unwrap()
        .queued;
    let first = queued[0].clone();
    queued.resize(MAX_WAITING - 1, first);
    let mut client = launched(state, ALICE);
    client.pin_directory(common::directory::pinned());
    *devices.client(ALICE) = client;
}

/// Cuts the dead device's queue short, so delivering it takes less time.
fn keep_last(devices: &mut Devices, count: usize) {
    let mut state = checkpoint(devices.client(ALICE));
    for contact in &mut state.pairwise_contacts {
        let queued = &mut contact.queued;
        queued.drain(..queued.len().saturating_sub(count));
    }
    let mut client = launched(state, ALICE);
    client.pin_directory(common::directory::pinned());
    *devices.client(ALICE) = client;
}

#[test]
fn a_full_queue_drops_its_oldest_messages_and_the_device_is_told_how_many() {
    let mut devices = alice_and_bob();
    nearly_full(&mut devices);
    devices.events(ALICE);
    send_numbered(&mut devices, 1..5);

    assert_eq!(
        devices.texts(BOB),
        numbered(0..5),
        "the others get them all"
    );
    let state = devices.state_of(ALICE, DEAD);
    assert_eq!((state.waiting, state.missed_messages), (2048, 3));
    let told: Vec<_> = devices
        .events(ALICE)
        .into_iter()
        .filter(|event| matches!(event, Body::DeviceMissedMessages(_)))
        .collect();
    assert_eq!(told.len(), 1, "the sender's host hears of it once");
    keep_last(&mut devices, 10);

    devices.unreachable.clear();
    devices.settle();
    let events = devices.events(DEAD);
    let gap = events
        .iter()
        .position(|event| matches!(event, Body::MessagesMissed(missed) if missed.count == 3));
    let first = events
        .iter()
        .position(|event| matches!(event, Body::DirectApplicationReceived(_)));
    assert!(gap.unwrap() < first.unwrap(), "the gap comes first");
    let last = events.iter().rev().find_map(|event| match event {
        Body::DirectApplicationReceived(received) => {
            Some(received.application.clone()?.application_id)
        }
        _ => None,
    });
    assert_eq!(last.as_deref(), Some("m4"));
    assert_eq!(devices.state_of(ALICE, DEAD).missed_messages, 0);
}

#[test]
fn a_message_no_device_has_room_for_is_refused_and_drops_nothing() {
    let mut devices = alice_and_bob();
    nearly_full(&mut devices);
    devices.publish(&common::directory::signed("bob", 2, &[(DEAD, 1)]));
    send_numbered(&mut devices, 1..2);

    let refused = devices.send(ALICE, "bob", "m2", "m2");
    assert!(
        matches!(
            refused,
            Err(Error::ClientFull("undelivered messages to this contact"))
        ),
        "{refused:?}"
    );
    let state = devices.state_of(ALICE, DEAD);
    assert_eq!((state.waiting, state.missed_messages), (2048, 0));
}

#[test]
fn large_messages_that_wait_are_bounded_by_bytes() {
    let mut devices = alice_and_bob();
    devices.unreachable.insert(DEAD);
    let large = "x".repeat(60 * 1024);
    for n in 0..80 {
        devices
            .send(ALICE, "bob", &format!("m{n}"), &format!("{n}{large}"))
            .unwrap();
        devices.settle();
    }

    let stored: usize = checkpoint(devices.client(ALICE))
        .waiting_payloads
        .iter()
        .map(|waiting| waiting.payload.len())
        .sum();
    assert!(stored <= 4 * 1024 * 1024, "{stored}");
    assert!(devices.state_of(ALICE, DEAD).missed_messages > 0);
    assert_eq!(devices.texts(BOB).len(), 80);
}

#[test]
fn a_removed_device_takes_what_waited_for_it_along() {
    let mut devices = alice_and_bob();
    devices.unreachable.insert(DEAD);
    send_numbered(&mut devices, 0..3);
    devices.publish(&common::directory::signed("bob", 2, &[(BOB, 1)]));

    let state = checkpoint(devices.client(ALICE));
    assert!(state.waiting_payloads.is_empty());
    assert!(state.pending_outbound.is_empty());
}

/// Bob's first message arrived, and so much is on its way to dead relays.
fn with_others_waiting(count: usize) -> Devices {
    let mut devices = alice_and_bob();
    send_numbered(&mut devices, 0..1);
    let mut state = checkpoint(devices.client(ALICE));
    state.pending_outbound = (0..count)
        .map(|index| proto::OutboundItem {
            item_id: format!("elsewhere-{index}"),
            kind: proto::OutboundKind::Pairwise as i32,
            destination: vec![9; 32],
            payload: vec![1],
            ..Default::default()
        })
        .collect();
    *devices.client(ALICE) = launched(state, ALICE);
    devices
}

#[test]
fn devices_on_dead_relays_do_not_hold_up_one_that_answers() {
    let mut devices = with_others_waiting(512);
    for text in ["m1", "m2"] {
        devices.send(ALICE, "bob", text, text).unwrap();
    }
    assert_eq!(devices.state_of(ALICE, BOB).waiting, 1, "one at a time");
    devices.settle();
    assert_eq!(devices.texts(BOB), numbered(0..3));
    assert_eq!(devices.texts(DEAD), numbered(0..3));
}

#[test]
fn copies_for_persons_leave_a_quarter_of_the_shared_queue_to_everyone_else() {
    let mut devices = with_others_waiting(768);
    devices.send(ALICE, "bob", "m1", "m1").unwrap();
    assert_eq!(snapshot(devices.client(ALICE)).pending_outbound.len(), 768);
    assert_eq!(devices.state_of(ALICE, BOB).waiting, 1);

    let gone = (0..9).map(|index| format!("elsewhere-{index}")).collect();
    devices
        .run(ALICE, |id| {
            ClientCommand::acknowledge_effects(id, gone, vec![])
        })
        .unwrap();
    devices.settle();
    assert_eq!(devices.texts(BOB), numbered(0..2));
}
