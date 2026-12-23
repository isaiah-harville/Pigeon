// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What one send and one receive cost with many chats open. A release-build
//! measurement: `scripts/measure-send-time.sh`.

use std::time::{Duration, Instant};

use pigeon_core::PersonId;

use super::devices::*;
use super::*;

const SAMPLES: usize = 21;
const LIMIT: Duration = Duration::from_millis(50);

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// The user has a phone and a laptop, and Bob, also with two devices, is among
/// the chats.
const OWN: usize = 0;
const BOB: usize = 2;

fn open_chats(devices: &mut Devices, chats: usize) {
    while devices.at(OWN).snapshot().unwrap().pairwise_contacts.len() < chats {
        let peer = devices.open("peer");
        let own_card = card::qr_payload(&devices.at(OWN).card().unwrap());
        let peer_card = card::qr_payload(&devices.at(peer).card().unwrap());
        devices.at(OWN).add_contact(&peer_card, true).unwrap();
        devices.at(peer).add_contact(&own_card, true).unwrap();
        devices.settle_among(&[OWN, peer]);
    }
}

/// The time to send to `to`, and to receive from the client at `from`.
fn measure(devices: &mut Devices, from: usize, to: &PersonId) -> (Duration, Duration) {
    let own = devices.at(OWN);
    let (own_id, mailbox) = (own.member_id(), own.mailbox_address());
    let (mut sends, mut receives) = (Vec::new(), Vec::new());
    for _ in 0..SAMPLES {
        let started = Instant::now();
        devices
            .at(OWN)
            .send_text(to, "how long does this take")
            .unwrap();
        sends.push(started.elapsed());
        devices.settle_among(&[OWN, 1, BOB, BOB + 1, from]);
        let peer = devices.at(from);
        let own = peer.find_by_member(&own_id).unwrap().clone();
        peer.send_text(&own, "and this").unwrap();
        for deposit in peer.pending_deposits().unwrap() {
            if deposit.recipient == mailbox {
                let started = Instant::now();
                devices.at(OWN).receive(&decode(&deposit));
                receives.push(started.elapsed());
            }
        }
        devices.settle_among(&[OWN, 1, BOB, BOB + 1, from]);
    }
    (median(sends), median(receives))
}

#[test]
#[ignore = "a release-build measurement; run scripts/measure-send-time.sh"]
fn a_send_with_200_device_chats_takes_under_50_ms() {
    let mut devices = Devices::of(&["own", "own", "bob", "bob"]);
    devices.at(OWN).add_person(&person("bob")).unwrap();
    devices.at(BOB).add_person(&person("own")).unwrap();
    devices.settle();
    for device in [BOB, BOB + 1] {
        devices
            .at(device)
            .send_text(&person("own"), "hello")
            .unwrap();
        devices.settle();
    }
    for chats in [50, 100, 200] {
        open_chats(&mut devices, chats);
        let contacts = devices.at(OWN).contacts();
        let alone = contacts.last().unwrap().person_id().unwrap();
        let last = devices.len() - 1;
        for (who, from, to) in [
            ("one device", last, alone),
            ("two devices", BOB, person("bob")),
        ] {
            let (send, receive) = measure(&mut devices, from, &to);
            println!(
                "{chats} chats, {who} and a copy for the laptop: send {send:?}, receive {receive:?}"
            );
            assert!(chats < 200 || send < LIMIT, "one send took {send:?}");
        }
    }
}
