// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Notes about old messages stay between the devices of one person.

mod common;

use common::chat::{member, register};
use common::devices::*;
use common::directory::*;
use common::snapshot;
use pigeon_core::{
    ClientCommand, DirectoryError, Error, PinnedDirectory, SigningKeypair, wire_proto as proto,
};
use proto::app_event::Body;
use proto::history_note::Body as Note;

const PHONE: u8 = 1;
const LAPTOP: u8 = 2;
const BOB: u8 = 3;
const TABLET: u8 = 4;

fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB])]);
    devices.add(&[PHONE, LAPTOP], "bob");
    devices.add(&[BOB], "alice");
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    for seed in [PHONE, LAPTOP, BOB] {
        devices.events(seed);
    }
    devices
}

fn tell(devices: &mut Devices, from: u8, to: u8, note: Note) -> Result<(), Error> {
    devices
        .run(from, |id| {
            let note_id = id.clone();
            ClientCommand::tell_device_of_history(id, note_id, member(to), note, vec![])
        })
        .map(drop)
}

fn progress(sequence: u64) -> proto::HistoryProgress {
    proto::HistoryProgress {
        transfer_id: vec![9; 16],
        sequence,
    }
}

fn heard(devices: &mut Devices, seed: u8) -> Vec<Note> {
    devices
        .events(seed)
        .into_iter()
        .filter_map(|event| match event {
            Body::DeviceNoteReceived(note) => note.history?.body,
            _ => None,
        })
        .collect()
}

#[test]
fn one_own_device_hears_a_note_and_the_others_do_not() {
    let mut devices = alice_and_bob();
    devices.join(TABLET, "alice");
    devices.publish(&signed("alice", 2, &[(PHONE, 1), (LAPTOP, 1), (TABLET, 2)]));
    let note = Note::Challenge(vec![7; 32]);
    tell(&mut devices, PHONE, TABLET, note.clone()).unwrap();
    let items = snapshot(devices.client(PHONE)).pending_outbound;
    assert!(
        items
            .iter()
            .all(|item| item.delivery() == proto::OutboundDelivery::Quiet)
    );
    devices.settle();

    assert_eq!(heard(&mut devices, TABLET), [note]);
    assert!(heard(&mut devices, LAPTOP).is_empty());
}

#[test]
fn no_note_goes_to_a_contact_or_to_a_device_that_left() {
    let mut devices = alice_and_bob();
    let refused = |sent| matches!(sent, Err(Error::Directory(DirectoryError::NotOwnDevice)));
    let note = || Note::Reveal(vec![7; 32]);
    assert!(refused(tell(&mut devices, PHONE, BOB, note())));
    tell(&mut devices, PHONE, LAPTOP, note()).unwrap();
    devices
        .give(PHONE, &signed("alice", 2, &[(PHONE, 1)]))
        .unwrap();
    assert!(refused(tell(&mut devices, PHONE, LAPTOP, note())));
}

#[test]
fn a_note_waiting_for_a_device_goes_when_the_device_does() {
    let mut devices = alice_and_bob();
    devices.unreachable.insert(LAPTOP);
    tell(&mut devices, PHONE, LAPTOP, Note::Taken(progress(1))).unwrap();
    assert_eq!(snapshot(devices.client(PHONE)).pending_outbound.len(), 1);
    devices
        .give(PHONE, &signed("alice", 2, &[(PHONE, 1)]))
        .unwrap();
    assert!(snapshot(devices.client(PHONE)).pending_outbound.is_empty());
}

#[test]
fn a_note_taken_back_never_arrives_and_the_ones_after_it_do() {
    let mut devices = alice_and_bob();
    devices.unreachable.insert(LAPTOP);
    for (id, sequence) in [("first", 1), ("second", 2), ("third", 3)] {
        let note = Note::Taken(progress(sequence));
        devices
            .run(PHONE, |command| {
                ClientCommand::tell_device_of_history(command, id, member(LAPTOP), note, vec![])
            })
            .unwrap();
    }
    let ids = vec!["first".into(), "second".into()];
    devices
        .run(PHONE, |command| {
            ClientCommand::withdraw_history_notes(command, member(LAPTOP), ids)
        })
        .unwrap();
    devices.unreachable.clear();
    devices.settle();
    assert_eq!(heard(&mut devices, LAPTOP), [Note::Taken(progress(3))]);
}

/// The tablet names Alice's account, and a directory Alice never pinned lists it
/// there.
#[test]
fn a_note_from_a_device_the_directory_does_not_list_is_refused() {
    let mut devices = alice_and_bob();
    devices.join(TABLET, "alice");
    let other = SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED);
    let pinned = PinnedDirectory::new(DIRECTORY, vec![other.public_key()]).unwrap();
    devices.client(TABLET).pin_directory(pinned);
    let forged = list("alice", 2, &[(PHONE, 1), (TABLET, 2)]).sign(&other);
    devices.give(TABLET, &forged.encode()).unwrap();
    let tablet_card = device(TABLET, 1).card.encode();
    let contact = proto::PairwiseRelationship::Contact;
    register(devices.client(PHONE), "added", tablet_card, contact);
    tell(&mut devices, TABLET, PHONE, Note::Taken(progress(1))).unwrap();
    devices.settle();
    assert!(heard(&mut devices, PHONE).is_empty());
    assert!(
        matches!(devices.refused[..], [.., (PHONE, Error::InvalidSignature)]),
        "{:?}",
        devices.refused
    );
}

#[test]
fn a_malformed_note_is_refused_before_it_is_sent() {
    let mut devices = alice_and_bob();
    let bundle = proto::HistoryBundle {
        sequence: 1,
        entries: Vec::new(),
        key: vec![1; 57],
        is_last: false,
        transfer_id: vec![9; 16],
    };
    for note in [
        Note::Challenge(vec![7; 31]),
        Note::Reveal(Vec::new()),
        Note::AnsweredMemberId(vec![7; 32]),
        Note::Taken(progress(0)),
        Note::Missing(progress(0)),
        Note::Taken(proto::HistoryProgress {
            transfer_id: vec![9; 15],
            sequence: 1,
        }),
        Note::Bundle(bundle),
        Note::Hello(proto::HistoryHello {
            name: "a".repeat(257),
            model: String::new(),
            commitment: vec![7; 32],
        }),
    ] {
        let sent = ClientCommand::tell_device_of_history("c", "n", member(LAPTOP), note, vec![]);
        let refused = match sent {
            Err(_) => true,
            Ok(command) => devices.client(PHONE).execute(command).is_err(),
        };
        assert!(refused);
    }
}
