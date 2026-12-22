// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::time::{Duration, Instant};

use pigeon_core::SigningKeypair;

use super::coordinator::{create_group, pending_item, trio};
use super::host_keys::{DeviceKeys, VAULT_KEY};
use super::*;

/// Carries `from`'s queued group message to `to` without letting the host of
/// `to` see it.
fn carry(from: &mut Client, to: &mut Client, label: &str) {
    let item = pending_item(from, proto::OutboundKind::GroupMessage).expect("a group message");
    from.forget_outbound(&item.item_id).unwrap();
    to.execute(ClientCommand::apply_group_message(label, item.payload).unwrap())
        .unwrap();
}

fn queued(client: &Client) -> bool {
    pending_item(client, proto::OutboundKind::GroupMessage).is_some()
}

#[test]
fn a_group_message_is_receipted_on_a_timer_once_the_host_has_it_and_the_sender_sees_the_count() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let group_id = hex::encode(group_id);
    drain(&mut alice);
    drain(&mut bob);
    let id = alice.send_group_text(&group_id, "nest at dawn").unwrap();
    drain(&mut alice);
    carry(&mut alice, &mut bob, "text");

    let hour = Instant::now() + Duration::from_secs(3600);
    bob.send_due_group_receipts(hour).unwrap();
    assert!(!queued(&bob), "the host has not recorded it");

    drain(&mut bob);
    let due = bob.next_group_receipts().expect("a scheduled receipt");
    bob.send_due_group_receipts(due - Duration::from_secs(1))
        .unwrap();
    assert!(!queued(&bob), "more messages may join the batch");
    bob.send_due_group_receipts(due).unwrap();
    assert!(queued(&bob));
    assert_eq!(bob.next_group_receipts(), None);

    carry(&mut bob, &mut alice, "receipt");
    assert_eq!(
        drain(&mut alice),
        [EventBody::GroupDelivered {
            group_id,
            message_id: id,
            delivered: 1,
            intended: 2,
        }]
    );
}

#[test]
fn receipts_a_closed_client_had_queued_go_out_as_soon_as_it_opens() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    alice
        .send_group_text(&hex::encode(group_id), "nest at dawn")
        .unwrap();
    carry(&mut alice, &mut bob, "text");
    drain(&mut bob);
    drop(bob);

    let mut bob = reopen(dirs[1].path());
    bob.send_due_group_receipts(Instant::now()).unwrap();
    assert!(queued(&bob));
}

#[test]
fn a_locked_device_is_not_woken_for_receipts_until_its_keys_are_back() {
    let dirs = [(); 2].map(|_| tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(3);
    let mut alice = client(dirs[0].path(), "Alice", "wss://a.relay.example/ws");
    let vault = Vault::create_with_key(dirs[1].path(), &VAULT_KEY).unwrap();
    let relays = vec!["wss://b.relay.example/ws".into()];
    let mut bob =
        Client::create_with_host_keys(Arc::new(vault), keys.clone(), "Bob", relays).unwrap();
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    let coordinator = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, _) = create_group(&mut alice, &mut [&mut bob], &coordinator);
    drain(&mut bob);
    alice
        .send_group_text(&hex::encode(group_id), "nest at dawn")
        .unwrap();
    carry(&mut alice, &mut bob, "text");
    drain(&mut bob);
    let due = bob.next_group_receipts().unwrap();

    keys.lock(true);
    bob.send_due_group_receipts(due).unwrap();
    assert!(!queued(&bob));
    assert_eq!(bob.next_group_receipts(), None, "nothing wakes the relays");

    keys.lock(false);
    bob.keys_available().unwrap();
    let due = bob.next_group_receipts().expect("scheduled again");
    bob.send_due_group_receipts(due).unwrap();
    assert!(queued(&bob));
}
