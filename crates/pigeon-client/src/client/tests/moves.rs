// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving relays: the card update each contact is sent, and reading a
//! dropped relay until nothing can still arrive there.

use pigeon_core::wire_proto;
use prost::Message;

use super::*;
use crate::client::relays::{CardUpdate, DROPPED_RELAY_TTL_MS};

const OLD: &str = "wss://old.relay.example/ws";
const NEW: &str = "wss://new.relay.example/ws";

/// Alice and Bob swapped cards in person; Bob reads `OLD`.
fn paired_on_old(a_dir: &Path, b_dir: &Path) -> (Client, Client) {
    let mut alice = client(a_dir, "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir, "Bob", OLD);
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    bob.add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    (alice, bob)
}

fn moved_relays(bodies: &[EventBody]) -> Vec<&[String]> {
    bodies
        .iter()
        .filter_map(|body| match body {
            EventBody::ContactRelaysChanged {
                contact,
                relay_urls,
            } if contact.name == "Bob" => Some(relay_urls.as_slice()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_relay_move_reaches_every_contact_and_keeps_their_trust() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    let before = alice.resolve("Bob").unwrap();

    bob.set_relays(vec![NEW.into()]).unwrap();
    let bodies = deliver(&mut bob, &mut alice);
    assert_eq!(moved_relays(&bodies), [[NEW]]);
    let after = alice.resolve("Bob").unwrap();
    assert_eq!(after.relays, [NEW]);
    assert_eq!(
        (
            &after.member_id,
            &after.name,
            after.relationship,
            &after.trust
        ),
        (
            &before.member_id,
            &before.name,
            before.relationship,
            &before.trust
        )
    );

    alice.send_text(&after, "after the move").unwrap();
    let deposits = alice.pending_deposits().unwrap();
    assert!(deposits.iter().all(|deposit| deposit.relay_url == NEW));
}

#[test]
fn an_older_card_update_arriving_late_does_not_move_a_contact_back() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    bob.set_relays(vec![NEW.into()]).unwrap();
    let first = bob.pending_deposits().unwrap();
    for deposit in &first {
        bob.deposit_confirmed(&deposit.item_id);
    }
    std::thread::sleep(std::time::Duration::from_millis(2));
    bob.set_relays(vec![OLD.into()]).unwrap();

    deliver(&mut bob, &mut alice);
    assert_eq!(alice.resolve("Bob").unwrap().relays, [OLD]);
    for deposit in &first {
        assert_eq!(
            alice.receive(&decode(deposit)).disposition(),
            Disposition::Consumed
        );
    }
    let late = drain(&mut alice);
    assert!(
        moved_relays(&late).is_empty(),
        "no event names relays Bob no longer reads"
    );
    assert_eq!(alice.resolve("Bob").unwrap().relays, [OLD]);
}

#[test]
fn moving_back_to_a_card_already_announced_still_reaches_contacts() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    for relay in [NEW, OLD, NEW] {
        std::thread::sleep(std::time::Duration::from_millis(2));
        bob.set_relays(vec![relay.into()]).unwrap();
        deliver(&mut bob, &mut alice);
        assert_eq!(
            alice.resolve("Bob").unwrap().relays,
            [relay],
            "the card for {relay} is the same as an earlier announcement"
        );
    }
}

#[test]
fn a_card_update_naming_someone_else_changes_nothing() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, bob) = paired_on_old(a_dir.path(), b_dir.path());
    let bob_contact = alice.resolve("Bob").unwrap();
    let mallory = wire_proto::ContactCard {
        version: 4,
        name: "Bob".into(),
        relay_urls: vec!["wss://mallory.relay.example/ws".into()],
        member_id: vec![7; 48],
        mailbox_address: vec![7; 32],
    }
    .encode_to_vec();
    let update = wire_proto::DirectContactCardUpdate {
        contact_card: mallory,
        issued_at_ms: u64::MAX,
    };
    let applied = alice
        .apply_card_update(&bob.member_id(), &bob_contact, &update)
        .unwrap();
    assert!(matches!(applied, CardUpdate::Forged));
    assert_eq!(alice.resolve("Bob").unwrap().relays, [OLD]);
}

#[test]
fn a_dropped_relay_is_read_until_every_contact_has_the_new_card() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    bob.set_relays(vec![NEW.into()]).unwrap();
    assert_eq!(bob.reading_relays(), [NEW, OLD]);
    assert!(bob.is_draining(OLD));
    assert!(
        !bob.relay_drained(OLD).unwrap(),
        "Alice has not got the card"
    );

    deliver(&mut bob, &mut alice);
    let receipt = deliver(&mut alice, &mut bob);
    assert!(
        !delivered_to(&receipt, "Alice"),
        "the card update's receipt is not a host event"
    );
    assert!(bob.relay_drained(OLD).unwrap());
    assert_eq!(bob.reading_relays(), [NEW]);
    drop(bob);
    assert_eq!(reopen(b_dir.path()).reading_relays(), [NEW]);
}

#[test]
fn a_dropped_relay_is_let_go_once_the_relay_has_expired_its_mail() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    bob.set_relays(vec![NEW.into()]).unwrap();
    bob.directory.dropped[0].dropped_at_ms -= DROPPED_RELAY_TTL_MS;
    assert_eq!(bob.reading_relays(), [NEW]);
    assert!(bob.relay_drained(OLD).unwrap());
}

#[test]
fn adding_a_dropped_relay_back_makes_it_an_ordinary_relay_again() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    bob.set_relays(vec![NEW.into()]).unwrap();
    bob.set_relays(vec![NEW.into(), OLD.into()]).unwrap();
    assert_eq!(bob.reading_relays(), [NEW, OLD]);
    assert!(!bob.is_draining(OLD));
}

#[test]
fn a_move_a_crash_left_unannounced_is_announced_on_reopen() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (_alice, mut bob) = paired_on_old(a_dir.path(), b_dir.path());
    bob.directory.relays = vec![NEW.into()];
    bob.directory.pending_move = Some("crashed-move".into());
    bob.save().unwrap();
    drop(bob);

    let bob = reopen(b_dir.path());
    let deposits = bob.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1, "one card update for Alice");
    assert_eq!(bob.directory.pending_move, None);
}

#[test]
fn a_contact_with_no_room_left_holds_up_only_their_own_card_update() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let (mut carol, mut bob) = paired_on_old(dirs[0].path(), dirs[1].path());
    let dave = client(dirs[2].path(), "Dave", "wss://d.relay.example/ws");
    let unopened = bob
        .add_contact(&card::qr_payload(&dave.card().unwrap()), true)
        .unwrap();
    while bob.send_text(&unopened, "unread").is_ok() {}

    assert!(matches!(
        bob.set_relays(vec![NEW.into()]),
        Err(ClientError::Core(pigeon_core::Error::ClientFull(_)))
    ));
    drop(bob);
    let mut bob = reopen(dirs[1].path());
    assert!(!bob.relay_drained(OLD).unwrap(), "Dave still writes there");
    let to_carol = carol.mailbox_address();
    for deposit in bob.pending_deposits().unwrap() {
        if deposit.recipient == to_carol {
            carol.receive(&decode(&deposit));
            bob.deposit_confirmed(&deposit.item_id);
        }
    }
    assert_eq!(moved_relays(&drain(&mut carol)), [[NEW]]);

    bob.remove_contact(&unopened).unwrap();
    bob.set_relays(vec![NEW.into()]).unwrap();
    assert_eq!(bob.directory.pending_move, None);
}
