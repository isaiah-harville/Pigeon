// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn an_event_from_a_contact_the_core_dropped_can_still_be_acknowledged() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "unread");
    let member = alice.member_id();
    bob.execute(ClientCommand::remove_pairwise_contact("removed", member).unwrap())
        .unwrap();

    assert_eq!(drain(&mut bob).len(), 1);
    assert!(bob.next_event().unwrap().is_none());
}

#[test]
fn acknowledging_twice_does_nothing_also_after_reopening() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "ack twice");
    let event = bob.next_event().unwrap().unwrap();
    bob.ack(&event.id).unwrap();
    let receipts = bob.pending_deposits().unwrap().len();
    bob.ack(&event.id).unwrap();
    drop(bob);

    let mut bob = reopen(b_dir.path());
    bob.ack(&event.id).unwrap();
    assert_eq!(
        bob.pending_deposits().unwrap().len(),
        receipts,
        "no second receipt"
    );
}

#[test]
fn the_delivery_receipt_waits_for_the_host_ack() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let id = send_unread(&mut alice, &mut bob, "receipt after ack");

    let event = bob.next_event().unwrap().unwrap();
    assert!(
        bob.pending_deposits().unwrap().is_empty(),
        "no receipt before the host acknowledges"
    );
    bob.ack(&event.id).unwrap();
    assert_eq!(bob.pending_deposits().unwrap().len(), 1);
    let bodies = deliver(&mut bob, &mut alice);
    assert!(
        bodies.iter().any(
            |body| matches!(body, EventBody::Delivered { message_id, .. } if *message_id == id)
        )
    );
}
