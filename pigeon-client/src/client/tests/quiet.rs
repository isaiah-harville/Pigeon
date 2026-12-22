// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The host hears about delivery only for ids it was given.

use super::*;

fn delivered(bodies: &[EventBody]) -> usize {
    bodies
        .iter()
        .filter(|body| matches!(body, EventBody::Delivered { .. }))
        .count()
}

#[test]
fn a_relay_added_beside_the_old_one_reports_no_delivery_the_host_never_asked_for() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    bob.set_relays(vec![
        "wss://b.relay.example/ws".into(),
        "wss://second.relay.example/ws".into(),
    ])
    .unwrap();
    assert_eq!(delivered(&settle(&mut bob, &mut alice)), 0);

    bob.set_relays(vec!["wss://third.relay.example/ws".into()])
        .unwrap();
    bob.set_relays(vec!["wss://fourth.relay.example/ws".into()])
        .unwrap();
    assert_eq!(delivered(&settle(&mut bob, &mut alice)), 0);
}

#[test]
fn accepting_by_vouching_reports_no_delivery_but_accepting_by_hand_does() {
    for vouched in [true, false] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
        let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
        let to_bob = alice
            .add_contact(&card::qr_payload(&bob.card().unwrap()), false)
            .unwrap();
        alice.send_text(&to_bob, "hi").unwrap();
        settle(&mut alice, &mut bob);
        if vouched {
            let card = alice.card().unwrap();
            bob.add_vouched_contact(&Attestation::new(&card, "Swings", "alice").unwrap())
                .unwrap();
        } else {
            bob.accept_request(&bob.resolve("alice").unwrap()).unwrap();
        }
        let expected = usize::from(!vouched);
        assert_eq!(delivered(&settle(&mut bob, &mut alice)), expected);
    }
}
