// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Devices of one person that vouch for each other (ADR 0023).

mod common;

use common::chat::*;
use common::devices::*;
use common::directory::*;
use common::linked::*;
use common::{checkpoint, snapshot};
use pigeon_core::wire_proto as proto;
use pigeon_core::{ClientCommand, DirectoryError, Error, LinkError, PersonId};
use proto::app_event::Body;

const PHONE: u8 = 1;
const TABLET: u8 = 2;
const BOB: u8 = 3;
const LAPTOP: u8 = 4;
const EVE: u8 = 5;

fn alice_with_a_tablet() -> Devices {
    let mut devices = alone(&[PHONE, TABLET, BOB, LAPTOP, EVE]);
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET, PHONE);
    devices
}

fn refusal(result: Result<(), Error>) -> LinkError {
    match result {
        Err(Error::Directory(DirectoryError::Link(error))) => error,
        other => panic!("not a link error: {other:?}"),
    }
}

#[test]
fn a_contact_learns_of_a_linked_device_and_both_devices_get_messages() {
    let mut devices = alice_with_a_tablet();

    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE, TABLET]));
    let told = changes(&devices.events(BOB));
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].added, [member(TABLET).as_bytes().to_vec()]);
    assert!(told[0].removed.is_empty());

    devices.write(BOB, person_of(PHONE), "to both").unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(PHONE), ["to both"]);
    assert_eq!(devices.only_texts(TABLET), ["to both"]);
    assert!(devices.refused.is_empty(), "{:?}", devices.refused);
}

#[test]
fn the_new_device_writes_to_a_contact_and_the_other_gets_a_copy() {
    let mut devices = alice_with_a_tablet();
    devices.register(TABLET, BOB);
    devices.settle();
    devices
        .write(TABLET, PersonId::Device(member(BOB)), "from the tablet")
        .unwrap();
    devices.settle();

    assert_eq!(devices.only_texts(BOB), ["from the tablet"]);
    assert_eq!(devices.only_texts(PHONE), ["from the tablet"]);
    let sender = devices.state_of(BOB, TABLET);
    assert_eq!(sender.person_id, person_of(PHONE).to_bytes());
    assert_eq!(
        sender.relationship,
        proto::PairwiseRelationship::Contact as i32
    );
}

#[test]
fn the_new_device_knows_its_person_only_after_the_other_confirmed() {
    let mut devices = alone(&[PHONE, TABLET]);
    let consent = devices.consent(PHONE, TABLET, PHONE).unwrap();
    assert_eq!(devices.client(TABLET).own_account().unwrap(), None);

    devices.approve(PHONE, TABLET, &consent).unwrap();
    devices.settle();
    assert!(devices.events(TABLET).iter().any(|event| matches!(
        event,
        Body::JoinedLinkedPerson(joined) if joined.linked_by == member(PHONE).as_bytes()
    )));
    assert_eq!(devices.devices_of(TABLET, PHONE), members(&[PHONE, TABLET]));
}

#[test]
fn a_device_that_did_not_agree_cannot_be_linked() {
    let mut devices = alone(&[PHONE, TABLET, EVE]);
    let for_eve = devices.consent(EVE, TABLET, EVE).unwrap();
    devices.register(PHONE, TABLET);
    devices.settle();
    assert_eq!(
        refusal(devices.approve(PHONE, TABLET, &for_eve)),
        LinkError::BadSignature
    );
}

#[test]
fn a_device_agrees_to_join_one_person_only() {
    let mut devices = alone(&[PHONE, TABLET, EVE]);
    devices.consent(PHONE, TABLET, PHONE).unwrap();
    assert_eq!(
        refusal(devices.consent(EVE, TABLET, EVE).map(|_| ())),
        LinkError::OtherPerson
    );
    devices.link(PHONE, TABLET, PHONE);
}

#[test]
fn a_removed_device_gets_nothing_sent_after_the_contact_heard() {
    let mut devices = alice_with_a_tablet();
    devices.unlink(PHONE, TABLET, &[]).unwrap();
    devices.settle();

    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE]));
    assert!(
        changes(&devices.events(TABLET))
            .iter()
            .any(|change| change.this_device_removed)
    );
    devices.write(BOB, person_of(PHONE), "without it").unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(PHONE), ["without it"]);
    assert!(devices.only_texts(TABLET).is_empty());
}

#[test]
fn the_first_device_can_be_removed_and_the_person_goes_on() {
    let mut devices = alice_with_a_tablet();
    devices.befriend(TABLET, BOB);
    devices.unlink(TABLET, PHONE, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[TABLET]));

    devices.link(TABLET, LAPTOP, PHONE);
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[TABLET, LAPTOP]));
    devices.write(BOB, person_of(PHONE), "still Alice").unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(LAPTOP), ["still Alice"]);
}

#[test]
fn a_device_outlives_every_device_on_its_way_to_the_first() {
    let mut devices = alice_with_a_tablet();
    devices.link(TABLET, LAPTOP, PHONE);
    devices.befriend(LAPTOP, BOB);
    devices.unlink(LAPTOP, TABLET, &[]).unwrap();
    devices.settle();
    devices.unlink(LAPTOP, PHONE, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[LAPTOP]));
    assert_eq!(devices.devices_of(LAPTOP, PHONE), members(&[LAPTOP]));
}

#[test]
fn what_a_removed_device_linked_goes_with_it_unless_it_is_kept() {
    for (keep, left) in [(&[][..], &[PHONE][..]), (&[LAPTOP], &[PHONE, LAPTOP])] {
        let mut devices = alice_with_a_tablet();
        devices.link(TABLET, LAPTOP, PHONE);
        devices.unlink(PHONE, TABLET, keep).unwrap();
        devices.settle();
        assert_eq!(devices.devices_of(BOB, PHONE), members(left));
    }
}

#[test]
fn a_removed_device_links_nobody_and_cannot_come_back() {
    let mut devices = alice_with_a_tablet();
    devices.befriend(TABLET, BOB);
    devices.unlink(PHONE, TABLET, &[]).unwrap();
    devices.lose(PHONE, TABLET);
    devices.settle();

    devices.link(TABLET, EVE, PHONE);
    devices.register(EVE, BOB);
    devices.settle();
    for seed in [PHONE, BOB] {
        assert_eq!(devices.devices_of(seed, PHONE), members(&[PHONE]), "{seed}");
    }
    let consent = devices.consent(PHONE, TABLET, PHONE);
    assert_eq!(refusal(consent.map(|_| ())), LinkError::WasRemoved);
}

#[test]
fn a_contact_who_missed_the_statement_gets_it_after_writing() {
    let mut devices = alone(&[PHONE, TABLET, BOB]);
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET, PHONE);
    devices.unlink(PHONE, TABLET, &[]).unwrap();
    devices.lose(PHONE, BOB);
    devices.settle();
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE, TABLET]));

    devices.write(BOB, person_of(PHONE), "hello").unwrap();
    devices.settle();
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE]));
}

#[test]
fn a_client_that_does_not_read_linked_devices_keeps_chatting_with_the_one_it_knows() {
    let mut devices = alone(&[PHONE, TABLET]);
    devices.enter(BOB, client(BOB));
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET, PHONE);
    assert!(devices.devices_of(BOB, PHONE).is_empty());

    devices
        .write(BOB, PersonId::Device(member(PHONE)), "hi")
        .unwrap();
    devices
        .write(PHONE, PersonId::Device(member(BOB)), "hey")
        .unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(PHONE), ["hi"]);
    assert_eq!(devices.only_texts(BOB), ["hey"]);
    assert_eq!(devices.only_texts(TABLET), ["hey"]);
    assert!(devices.refused.is_empty(), "{:?}", devices.refused);
}

#[test]
fn a_linked_device_asks_a_contact_who_cannot_know_it_and_a_lone_device_may_not() {
    let mut devices = alone(&[PHONE, TABLET, LAPTOP]);
    devices.enter(BOB, client(BOB));
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET, PHONE);
    let introduce = |devices: &mut Devices, from: u8, text: &str| {
        devices.register(from, BOB);
        let to = PersonId::Device(member(BOB));
        let card = card_of(from).encode();
        devices.run(from, |id| {
            ClientCommand::send_to_person(id, to, application(text, message(text)), vec![], card)
        })
    };
    introduce(&mut devices, TABLET, "a request").unwrap();
    devices.settle();

    let asked = devices
        .events(BOB)
        .into_iter()
        .find_map(|event| match event {
            Body::DirectApplicationReceived(received) => Some(received),
            _ => None,
        });
    assert_eq!(asked.unwrap().sender_contact_card, card_of(TABLET).encode());
    assert_eq!(
        devices.state_of(BOB, TABLET).relationship,
        proto::PairwiseRelationship::IncomingRequest as i32
    );

    let refused = introduce(&mut devices, LAPTOP, "no");
    assert!(matches!(refused, Err(Error::InvalidSignature)));
}

#[test]
fn a_block_of_one_device_holds_for_a_stranger_who_is_the_same_person() {
    let mut devices = alone(&[PHONE, TABLET, BOB]);
    devices.befriend(PHONE, BOB);
    devices
        .run(BOB, |id| {
            ClientCommand::block_pairwise_contact(id, member(PHONE))
        })
        .unwrap();
    devices.link(PHONE, TABLET, PHONE);
    devices.register(TABLET, BOB);
    devices.settle();
    let state = snapshot(devices.client(BOB));
    assert!(
        state.pairwise_contacts.is_empty(),
        "{:?}",
        state.pairwise_contacts
    );
}

#[test]
fn everything_survives_a_restart() {
    let mut devices = alice_with_a_tablet();
    for seed in [PHONE, TABLET, BOB] {
        devices.relaunch_linked(seed);
    }
    devices.write(BOB, person_of(PHONE), "after").unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(TABLET), ["after"]);
}

/// The client of `seed` as someone made it who changed its stored state.
fn tampered(devices: &mut Devices, seed: u8, account: Option<proto::AccountName>) {
    let mut state = checkpoint(devices.client(seed));
    state.own_account = account;
    let mut client = launched(state, seed);
    client.pin_directory(pinned());
    client.read_linked_devices();
    devices.enter(seed, client);
}

fn refusals_at(devices: &Devices, seed: u8) -> usize {
    devices.refused.iter().filter(|(at, _)| *at == seed).count()
}

#[test]
fn a_device_of_a_directory_account_cannot_become_a_linked_person() {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB])]);
    for seed in [PHONE, LAPTOP, BOB] {
        devices.client(seed).read_linked_devices();
    }
    devices.add(&[BOB], "alice");
    devices.add(&[PHONE], "bob");
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    assert_eq!(devices.only_texts(BOB), ["hello"]);
    let refused = devices.client(PHONE).check_can_link(None);
    assert_eq!(refusal(refused), LinkError::HasDirectoryAccount);
    let refused = devices.client(PHONE).check_can_be_linked(None);
    assert_eq!(refusal(refused), LinkError::HasDirectoryAccount);

    tampered(&mut devices, PHONE, Some(linked_account(PHONE)));
    let before = refusals_at(&devices, BOB);
    devices
        .write(PHONE, PersonId::Device(member(BOB)), "as someone else")
        .unwrap();
    devices.settle();
    assert_eq!(refusals_at(&devices, BOB), before + 1);
    assert!(devices.only_texts(BOB).is_empty());
    assert_eq!(
        devices.state_of(BOB, PHONE).person_id,
        person("alice").to_bytes()
    );
}

#[test]
fn a_linked_device_cannot_become_one_of_a_directory_account() {
    let mut devices = alice_with_a_tablet();
    devices.client(TABLET).pin_directory(pinned());
    let refused = devices.run(TABLET, |id| ClientCommand::set_own_account(id, "alice"));
    assert!(matches!(
        refused.map(|_| ()),
        Err(Error::Directory(DirectoryError::AccountAlreadySet))
    ));

    tampered(
        &mut devices,
        PHONE,
        Some(proto::AccountName {
            directory: DIRECTORY.into(),
            account: "alice".into(),
        }),
    );
    let before = refusals_at(&devices, BOB);
    devices
        .write(PHONE, PersonId::Device(member(BOB)), "as someone else")
        .unwrap();
    devices.settle();
    assert_eq!(refusals_at(&devices, BOB), before + 1);
    assert_eq!(
        devices.state_of(BOB, PHONE).person_id,
        person_of(PHONE).to_bytes()
    );
}

#[test]
fn no_directory_can_take_the_name_of_linked_devices() {
    let name = linked_account(PHONE);
    let listed = pigeon_core::AccountName::new(&name.directory, "alice");
    assert!(matches!(
        listed.map(|_| ()),
        Err(DirectoryError::ReservedName)
    ));
    let keys = vec![key().public_key()];
    assert!(pigeon_core::PinnedDirectory::new(&name.directory, keys).is_err());
}

#[test]
fn a_stranger_shows_other_devices_only_once_accepted() {
    let mut devices = alone(&[PHONE, TABLET, BOB]);
    devices.link(PHONE, TABLET, PHONE);
    devices.register(PHONE, BOB);
    devices.settle();
    assert!(devices.devices_of(BOB, PHONE).is_empty());
    assert!(changes(&devices.events(BOB)).is_empty());

    devices.register(BOB, PHONE);
    devices.settle();
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE, TABLET]));
}

#[test]
fn not_mine_is_refused_for_a_linked_person() {
    let mut devices = alice_with_a_tablet();
    let refused = devices.run(PHONE, |id| ClientCommand::reject_device(id, member(TABLET)));
    assert_eq!(refusal(refused.map(|_| ())), LinkError::UseUnlink);
    assert_eq!(devices.devices_of(PHONE, PHONE), members(&[PHONE, TABLET]));
}

#[test]
fn a_device_card_reaches_the_contacts() {
    let mut devices = alice_with_a_tablet();
    let moved = pigeon_core::ContactCard::new(
        &common::TestIdentity::new(PHONE).root_public(),
        "Moved phone",
        vec!["wss://other.example/ws".into()],
    )
    .unwrap();
    devices
        .run(PHONE, |id| ClientCommand::set_linked_card(id, &moved))
        .unwrap();
    devices.settle();
    for seed in [BOB, TABLET] {
        let person = devices
            .client(seed)
            .person(&person_of(PHONE))
            .unwrap()
            .unwrap();
        let card = person.list().unwrap().card_of(&member(PHONE)).unwrap();
        assert_eq!(card.name(), "Moved phone");
    }
}
