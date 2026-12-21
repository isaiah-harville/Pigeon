// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Applying what a process without the vault spooled from the relay.

use super::*;
use crate::spool::Spool;

/// Queues a text from `from` to `to` and returns the relay frame it makes,
/// as a drainer would have spooled it.
fn spooled_text(from: &mut Client, to: &str, text: &str) -> Vec<u8> {
    let contact = from.resolve(to).unwrap();
    from.send_text(&contact, text).unwrap();
    let deposits = from.pending_deposits().unwrap();
    assert_eq!(deposits.len(), 1);
    from.deposit_confirmed(&deposits[0].item_id);
    decode(&deposits[0])
}

fn texts(bodies: &[EventBody]) -> Vec<&str> {
    bodies
        .iter()
        .filter_map(message)
        .map(|(_, text, _)| text)
        .collect()
}

#[test]
fn a_spooled_message_becomes_one_event_even_when_applied_twice() {
    let (a_dir, b_dir, s_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let spool = Spool::new(s_dir.path().to_path_buf());
    let frame = spooled_text(&mut alice, "Bob", "while you were away");
    spool.store(&frame).unwrap();

    let applied = bob.receive_spool(&spool).unwrap();
    assert_eq!(
        applied,
        SpoolApplied {
            applied: 1,
            kept: 0
        }
    );
    assert!(spool.entries().unwrap().is_empty());
    assert_eq!(texts(&drain(&mut bob)), ["while you were away"]);

    // A crash between applying the entry and deleting it leaves it spooled.
    spool.store(&frame).unwrap();
    let mut bob = {
        drop(bob);
        reopen(b_dir.path())
    };
    let replayed = bob.receive_spool(&spool).unwrap();
    assert_eq!(
        replayed,
        SpoolApplied {
            applied: 1,
            kept: 0
        }
    );
    assert!(spool.entries().unwrap().is_empty());
    assert!(texts(&drain(&mut bob)).is_empty());
}

#[test]
fn spooled_messages_apply_in_the_order_they_were_spooled() {
    let (a_dir, b_dir, s_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let spool = Spool::new(s_dir.path().to_path_buf());
    for text in ["one", "two", "three"] {
        spool.store(&spooled_text(&mut alice, "Bob", text)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    assert_eq!(bob.receive_spool(&spool).unwrap().applied, 3);
    assert_eq!(texts(&drain(&mut bob)), ["one", "two", "three"]);
}

#[test]
fn an_envelope_for_another_mailbox_is_consumed_and_removed() {
    let (a_dir, b_dir, s_dir) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (_alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let spool = Spool::new(s_dir.path().to_path_buf());
    spool
        .store(&spooled_text(&mut bob, "Alice", "not for Bob"))
        .unwrap();
    spool.store(b"not a relay frame").unwrap();

    let applied = bob.receive_spool(&spool).unwrap();
    assert_eq!(
        applied,
        SpoolApplied {
            applied: 2,
            kept: 0
        }
    );
    assert!(spool.entries().unwrap().is_empty());
    assert!(texts(&drain(&mut bob)).is_empty());
}

#[test]
fn the_root_seed_is_the_key_whose_digest_names_the_member() {
    let dir = tempfile::tempdir().unwrap();
    let bob = client(dir.path(), "Bob", "wss://b.relay.example/ws");
    let seed = bob.root_seed().unwrap();
    let key = pigeon_core::SigningKeypair::from_seed(&seed);
    assert_eq!(MemberId::of(&key.public_key()), bob.member_id());
    assert_eq!(
        pigeon_core::mailbox_address(&key.public_key()),
        bob.mailbox_address()
    );
}
