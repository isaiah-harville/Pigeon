// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A crash at any write of a send or a receive loses no message, delivers none
//! twice, and never leaves a chat behind the rest of the client.

use super::*;
use crate::event::Event;
use crate::vault::crash;

pub(super) fn copy(from: &Path) -> tempfile::TempDir {
    let to = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.path().join(entry.file_name())).unwrap();
    }
    to
}

fn texts(bodies: &[EventBody]) -> Vec<String> {
    let messages = bodies.iter().filter_map(message);
    messages.map(|(_, text, _)| text.to_owned()).collect()
}

/// What a host does with its events: keep each one, then acknowledge it.
fn hand_over(client: &mut Client, kept: &mut Vec<Event>) -> Result<(), ClientError> {
    while let Some(event) = client.next_event()? {
        kept.push(event.clone());
        client.ack(&event.id)?;
    }
    Ok(())
}

/// Alice and Bob on disk, with a chat both have used.
fn on_disk() -> (tempfile::TempDir, tempfile::TempDir) {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("bob").unwrap();
    alice.send_text(&to_bob, "before").unwrap();
    settle(&mut alice, &mut bob);
    (a_dir, b_dir)
}

#[test]
fn a_send_interrupted_at_any_write_can_be_repeated() {
    let (a_dir, b_dir) = on_disk();
    let id = new_uuid();
    for steps in 0.. {
        let (a_dir, b_dir) = (copy(a_dir.path()), copy(b_dir.path()));
        let send = |alice: &mut Client| {
            let to_bob = alice.resolve("bob").unwrap();
            alice.send_message(&to_bob, &"once".into(), None, Some(&id))
        };
        let mut alice = reopen(a_dir.path());
        let (_, crashed) = crash::after(steps, || send(&mut alice));
        drop(alice);

        let (mut alice, mut bob) = (reopen(a_dir.path()), reopen(b_dir.path()));
        send(&mut alice).unwrap();
        assert_eq!(texts(&settle(&mut alice, &mut bob)), ["once"], "{steps}");
        let to_alice = bob.resolve("alice").unwrap();
        bob.send_text(&to_alice, "got it").unwrap();
        assert_eq!(texts(&settle(&mut bob, &mut alice)), ["got it"], "{steps}");
        if !crashed {
            assert!(steps >= 2, "a send takes only {steps} writes");
            return;
        }
    }
}

#[test]
fn a_receive_interrupted_at_any_write_takes_the_relays_next_copy() {
    let (a_dir, b_dir) = on_disk();
    let mut alice = reopen(a_dir.path());
    let to_bob = alice.resolve("bob").unwrap();
    alice.send_text(&to_bob, "once").unwrap();
    let frame = decode(&alice.pending_deposits().unwrap()[0]);
    drop(alice);
    for steps in 0.. {
        let (a_dir, b_dir) = (copy(a_dir.path()), copy(b_dir.path()));
        let mut bob = reopen(b_dir.path());
        let mut handed_over = Vec::new();
        let (_, crashed) = crash::after(steps, || {
            bob.receive(&frame);
            hand_over(&mut bob, &mut handed_over)
        });
        drop(bob);

        let (mut alice, mut bob) = (reopen(a_dir.path()), reopen(b_dir.path()));
        assert_eq!(
            bob.receive(&frame).disposition(),
            Disposition::Consumed,
            "{steps}"
        );
        hand_over(&mut bob, &mut handed_over).unwrap();
        handed_over.dedup_by(|again, first| again.id == first.id);
        let bodies: Vec<_> = handed_over.into_iter().map(|event| event.body).collect();
        assert_eq!(texts(&bodies), ["once"], "{steps}");
        settle(&mut bob, &mut alice);
        let to_bob = alice.resolve("bob").unwrap();
        alice.send_text(&to_bob, "next").unwrap();
        let read = texts(&settle(&mut alice, &mut bob));
        assert_eq!(read, ["next"], "{steps}");
        if !crashed {
            assert!(steps >= 2, "a receive takes only {steps} writes");
            return;
        }
    }
}
