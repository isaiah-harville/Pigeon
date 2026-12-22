// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What one send and one receive cost with many chats open. A release-build
//! measurement: `scripts/measure-send-time.sh`.

use std::time::{Duration, Instant};

use super::*;

const SAMPLES: usize = 21;
const LIMIT: Duration = Duration::from_millis(50);

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[test]
#[ignore = "a release-build measurement; run scripts/measure-send-time.sh"]
fn a_send_with_200_device_chats_takes_under_50_ms() {
    let own_dir = tempfile::tempdir().unwrap();
    let mut own = client(own_dir.path(), "Own", "wss://a.relay.example/ws");
    let mut peers: Vec<(tempfile::TempDir, Client, Contact)> = Vec::new();
    for chats in [50, 100, 200] {
        while peers.len() < chats {
            let dir = tempfile::tempdir().unwrap();
            let name = format!("Peer {}", peers.len());
            let mut peer = client(dir.path(), &name, "wss://b.relay.example/ws");
            let contact = own
                .add_contact(&card::qr_payload(&peer.card().unwrap()), true)
                .unwrap();
            peer.add_contact(&card::qr_payload(&own.card().unwrap()), true)
                .unwrap();
            settle(&mut own, &mut peer);
            peers.push((dir, peer, contact));
        }
        let (mut sends, mut receives) = (Vec::new(), Vec::new());
        for (_, peer, contact) in peers.iter_mut().rev().take(SAMPLES) {
            let started = Instant::now();
            own.send_text(contact, "how long does this take").unwrap();
            sends.push(started.elapsed());
            deliver(&mut own, peer);
            let to_own = peer.contacts()[0].clone();
            peer.send_text(&to_own, "and this").unwrap();
            for deposit in peer.pending_deposits().unwrap() {
                let frame = decode(&deposit);
                let started = Instant::now();
                own.receive(&frame);
                receives.push(started.elapsed());
            }
            settle(&mut own, peer);
        }
        let (send, receive) = (median(sends), median(receives));
        println!("{chats} chats: send {send:?}, receive {receive:?}");
        assert!(chats < 200 || send < LIMIT, "one send took {send:?}");
    }
}
