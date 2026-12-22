// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto::OutboundDelivery;

use super::*;
use crate::change::{self, MessageChange, MessageChangeRefusal, Original};

fn deliveries(client: &Client) -> Vec<OutboundDelivery> {
    client
        .pending_deposits()
        .unwrap()
        .iter()
        .map(|deposit| deposit.delivery)
        .collect()
}

fn original(sender: &str) -> Original<'_> {
    Original {
        sender,
        recorded_at_ms: now_ms(),
        deleted: false,
        has_attachments: false,
    }
}

#[test]
fn an_edit_and_a_delete_reach_the_contact_from_their_authenticated_sender() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    let id = alice.send_text(&to_bob, "see you at 5").unwrap();
    deliver(&mut alice, &mut bob);

    let edit_id = alice.edit_text(&to_bob, &id, "see you at 6", None).unwrap();
    assert_eq!(deliveries(&alice), vec![OutboundDelivery::Quiet]);
    let edited = deliver(&mut alice, &mut bob);
    let alice_id = hex::encode(alice.member_id().as_bytes());
    let [EventBody::MessageEdited {
        from,
        edit_id: received_edit,
        message_id,
        text,
    }] = &edited[..]
    else {
        panic!("expected one edit, got {edited:?}")
    };
    assert_eq!((received_edit, message_id), (&edit_id, &id));
    assert_eq!(text, "see you at 6");
    assert_eq!(from.member_id, alice_id);
    let edit = MessageChange::Edit { empty_text: false };
    assert_eq!(
        change::check(edit, original(&alice_id), &from.member_id, now_ms()),
        Ok(())
    );

    alice.delete_for_everyone(&to_bob, &id).unwrap();
    assert_eq!(deliveries(&alice), vec![OutboundDelivery::Quiet]);
    let deleted = deliver(&mut alice, &mut bob);
    assert!(
        matches!(&deleted[..], [EventBody::MessageDeleted { from, message_id, .. }]
            if from.member_id == alice_id && *message_id == id),
        "{deleted:?}"
    );
}

#[test]
fn an_edit_that_names_the_original_sender_in_its_text_is_still_from_its_real_sender() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let (mut alice, mut bob) = paired(dirs[0].path(), dirs[1].path());
    let mut mallory = client(dirs[2].path(), "Mallory", "wss://m.relay.example/ws");
    mallory
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&mallory.card().unwrap()), true)
        .unwrap();
    settle(&mut mallory, &mut bob);

    let id = alice
        .send_text(&alice.resolve("Bob").unwrap(), "the code is 1234")
        .unwrap();
    deliver(&mut alice, &mut bob);
    let alice_id = hex::encode(alice.member_id().as_bytes());

    mallory
        .edit_text(&mallory.resolve("Bob").unwrap(), &id, &alice_id, None)
        .unwrap();
    let forged = deliver(&mut mallory, &mut bob);
    let [EventBody::MessageEdited { from, .. }] = &forged[..] else {
        panic!("expected one edit, got {forged:?}")
    };
    assert_eq!(from.member_id, hex::encode(mallory.member_id().as_bytes()));
    assert_eq!(
        change::check(
            MessageChange::Edit { empty_text: false },
            original(&alice_id),
            &from.member_id,
            now_ms()
        ),
        Err(MessageChangeRefusal::NotOriginalSender)
    );
}

#[test]
fn read_receipts_round_trip_in_batches_of_at_most_128_ids() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let id = alice
        .send_text(&alice.resolve("Bob").unwrap(), "hello")
        .unwrap();
    deliver(&mut alice, &mut bob);
    deliver(&mut bob, &mut alice);

    let to_alice = bob.resolve("Alice").unwrap();
    bob.mark_read(&to_alice, std::slice::from_ref(&id)).unwrap();
    assert_eq!(deliveries(&bob), vec![OutboundDelivery::Quiet]);
    let read = deliver(&mut bob, &mut alice);
    assert!(
        matches!(&read[..], [EventBody::Read { by, message_ids, .. }]
            if by.name == "Bob" && *message_ids == vec![id.clone()]),
        "{read:?}"
    );

    let many: Vec<String> = (0..130).map(|_| new_uuid()).collect();
    bob.mark_read(&to_alice, &many).unwrap();
    assert_eq!(deliveries(&bob).len(), 2);
}

#[test]
fn typing_travels_live_and_needs_an_accepted_contact() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    alice
        .set_typing(&alice.resolve("Bob").unwrap(), true)
        .unwrap();
    assert_eq!(deliveries(&alice), vec![OutboundDelivery::Live]);
    let typing = deliver(&mut alice, &mut bob);
    assert!(
        matches!(&typing[..], [EventBody::Typing { from, typing: true }] if from.name == "Alice"),
        "{typing:?}"
    );

    let c_dir = tempfile::tempdir().unwrap();
    let carol = client(c_dir.path(), "Carol", "wss://c.relay.example/ws");
    let to_carol = alice
        .add_contact(&card::share_link(&carol.card().unwrap()), false)
        .unwrap();
    assert!(matches!(
        alice.set_typing(&to_carol, true),
        Err(ClientError::NotAllowed(_))
    ));
}

#[test]
fn a_group_read_receipt_leaves_out_messages_from_a_blocked_or_former_member() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = super::coordinator::trio(&dirs);
    let key = pigeon_core::SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) =
        super::coordinator::create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let group_id = hex::encode(group_id);
    drain(&mut alice);
    alice.block(&alice.resolve("Bob").unwrap()).unwrap();
    let group_items = |alice: &Client| {
        let kind = proto::OutboundKind::GroupMessage as i32;
        let pending = alice.snapshot().unwrap().pending_outbound;
        pending.iter().filter(|item| item.kind == kind).count()
    };
    let before = group_items(&alice);
    let bob_id = hex::encode(bob.member_id().as_bytes());
    let carol_id = hex::encode(carol.member_id().as_bytes());
    let (from_bob, from_carol) = (hex::encode([1; 16]), hex::encode([2; 16]));

    alice
        .mark_group_read(&group_id, &[(bob_id.clone(), from_bob.clone())])
        .unwrap();
    assert_eq!(group_items(&alice), before, "nothing tells Bob he was read");

    let former = (hex::encode([9; 48]), hex::encode([3; 16]));
    alice
        .mark_group_read(
            &group_id,
            &[(bob_id, from_bob), former, (carol_id, from_carol)],
        )
        .unwrap();
    assert_eq!(group_items(&alice), before + 1, "Carol's message is read");
}
