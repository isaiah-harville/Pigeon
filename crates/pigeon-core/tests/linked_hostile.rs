// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a changed client can say about linked devices, and a consent that was
//! taken back (ADR 0023).

mod common;

use common::chat::*;
use common::devices::*;
use common::linked::*;
use common::{TestIdentity, checkpoint};
use pigeon_core::wire_proto as proto;
use pigeon_core::{ClientCommand, IdentityPurpose, PersonId, SecureIdentity};
use prost::Message;

const PHONE: u8 = 1;
const TABLET: u8 = 2;
const BOB: u8 = 3;
const LAPTOP: u8 = 4;
const EVE: u8 = 5;
const NOBODYS: u8 = 6;
const CAROL: u8 = 7;

fn link(first: u8, by: u8, device: u8) -> proto::DeviceLink {
    let sign = |signer: u8, domain: &str| {
        let ids = [first, by, device].map(|seed| member(seed).as_bytes().to_vec());
        let transcript = [domain.as_bytes(), &ids.concat()].concat();
        let signer = TestIdentity::new(signer);
        signer.sign(IdentityPurpose::Root, &transcript).unwrap()
    };
    proto::DeviceLink {
        device_key: TestIdentity::new(device).root_public().to_vec(),
        linked_by: member(by).as_bytes().to_vec(),
        link_signature: sign(by, "pigeon.device-link.v1").to_vec(),
        consent_signature: sign(device, "pigeon.device-link-consent.v1").to_vec(),
    }
}

fn statement(first: u8, links: &[(u8, u8)], removed: &[u8], cards: &[u8]) -> proto::LinkedDevices {
    let mut links = links.to_vec();
    links.sort_by_key(|(by, device)| (member(*device), member(*by)));
    let sorted = |seeds: &[u8]| {
        let mut seeds = seeds.to_vec();
        seeds.sort_by_key(|seed| member(*seed));
        seeds
    };
    proto::LinkedDevices {
        first_device_key: TestIdentity::new(first).root_public().to_vec(),
        links: links
            .iter()
            .map(|(by, device)| link(first, *by, *device))
            .collect(),
        removed: sorted(removed)
            .iter()
            .map(|seed| proto::RemovedDevice {
                member_id: member(*seed).as_bytes().to_vec(),
                kept_member_ids: Vec::new(),
            })
            .collect(),
        contact_cards: sorted(cards)
            .iter()
            .map(|seed| card_of(*seed).encode())
            .collect(),
    }
}

/// Makes `seed` tell every contact `said` of the person whose first device is
/// `first`, whatever is true.
fn claim(devices: &mut Devices, seed: u8, first: u8, said: &proto::LinkedDevices) {
    let mut state = checkpoint(devices.client(seed));
    state.own_account = Some(linked_account(first));
    let PersonId::Account(id) = person_of(first) else {
        unreachable!("a linked person has an account")
    };
    state.persons.retain(|person| person.person_id != id);
    state.persons.push(proto::StoredPerson {
        person_id: id.to_vec(),
        linked_devices: said.encode_to_vec(),
        linked_version: 1,
        ..Default::default()
    });
    for contact in &mut state.pairwise_contacts {
        contact.told_own_list.clear();
    }
    let mut client = launched(state, seed);
    client.read_linked_devices();
    devices.enter(seed, client);
}

fn write_to(devices: &mut Devices, from: u8, to: u8, text: &str) {
    let _ = devices.write(from, PersonId::Device(member(to)), text);
    devices.settle();
}

#[test]
fn a_statement_with_a_link_that_leads_nowhere_is_refused_for_good() {
    let mut devices = alone(&[BOB, LAPTOP, EVE]);
    devices.befriend(EVE, BOB);
    devices.link(EVE, LAPTOP, EVE);
    let nowhere = [(LAPTOP, NOBODYS), (NOBODYS, LAPTOP)];
    claim(
        &mut devices,
        EVE,
        EVE,
        &statement(EVE, &nowhere, &[], &[EVE]),
    );
    write_to(&mut devices, EVE, BOB, "x");

    let at_bob: Vec<_> = devices
        .refused
        .iter()
        .filter(|(at, _)| *at == BOB)
        .collect();
    assert!(!at_bob.is_empty());
    assert!(at_bob.iter().all(|(_, error)| !error.may_clear()));
    assert_eq!(devices.devices_of(BOB, EVE), members(&[EVE, LAPTOP]));
}

#[test]
fn an_offer_that_cannot_be_taken_stops_no_other_contact_and_no_removal() {
    let mut devices = alone(&[PHONE, TABLET, BOB, LAPTOP, EVE, CAROL]);
    devices.befriend(BOB, PHONE);
    devices.link(BOB, LAPTOP, BOB);
    devices.link(CAROL, TABLET, CAROL);
    devices.register(EVE, BOB);
    devices.register(CAROL, BOB);
    devices.settle();
    let mut state = checkpoint(devices.client(BOB));
    for contact in &mut state.pairwise_contacts {
        if contact.member_id == member(EVE).as_bytes() {
            contact.offered_linked_devices = vec![1];
        }
    }
    let mut bob = launched(state, BOB);
    bob.read_linked_devices();
    devices.enter(BOB, bob);

    devices.register(BOB, EVE);
    devices.register(BOB, CAROL);
    assert_eq!(devices.devices_of(BOB, CAROL), members(&[CAROL, TABLET]));
    devices.unlink(BOB, LAPTOP, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.devices_of(PHONE, BOB), members(&[BOB]));
}

#[test]
fn strangers_who_name_a_blocked_device_do_not_grow_the_block_list() {
    let mut devices = alone(&[BOB, EVE]);
    devices.befriend(EVE, BOB);
    devices
        .run(BOB, |id| {
            ClientCommand::block_pairwise_contact(id, member(EVE))
        })
        .unwrap();
    for stranger in 20..23 {
        devices.enter(stranger, linkable(stranger));
        devices.register(stranger, BOB);
        let said = statement(stranger, &[], &[EVE], &[stranger]);
        claim(&mut devices, stranger, stranger, &said);
        devices.settle();
    }
    let state = checkpoint(devices.client(BOB));
    assert_eq!(state.blocked_pairwise_members, [member(EVE).as_bytes()]);
    assert!(state.pairwise_contacts.is_empty());
}

#[test]
fn a_consent_that_was_taken_back_links_nobody_until_it_is_given_again() {
    let mut devices = alone(&[TABLET, EVE, BOB]);
    devices.befriend(TABLET, BOB);
    let consent = devices.consent(EVE, TABLET, EVE).unwrap();
    devices
        .run(TABLET, ClientCommand::withdraw_link_consent)
        .unwrap();
    devices.register(TABLET, EVE);
    devices.approve(EVE, TABLET, &consent).unwrap();
    devices.settle();

    assert_eq!(devices.client(TABLET).own_account().unwrap(), None);
    assert!(devices.devices_of(TABLET, EVE).is_empty());
    write_to(&mut devices, TABLET, BOB, "for Bob");
    assert_eq!(devices.only_texts(BOB), ["for Bob"]);
    assert_eq!(devices.only_texts(EVE), [""; 0]);

    devices.consent(EVE, TABLET, EVE).unwrap();
    let mut state = checkpoint(devices.client(EVE));
    for contact in &mut state.pairwise_contacts {
        contact.told_own_list.clear();
    }
    let mut eve = launched(state, EVE);
    eve.read_linked_devices();
    devices.enter(EVE, eve);
    write_to(&mut devices, EVE, TABLET, "again");
    assert!(devices.client(TABLET).own_account().unwrap().is_some());
}

#[test]
fn a_contact_cannot_ask_what_the_user_knows_of_someone_else() {
    let mut devices = alone(&[PHONE, TABLET, BOB, EVE]);
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET, PHONE);
    devices.befriend(EVE, BOB);
    let said = statement(PHONE, &[(PHONE, TABLET)], &[], &[PHONE, TABLET]);
    claim(&mut devices, EVE, PHONE, &said);
    write_to(&mut devices, EVE, BOB, "hi");
    let mut state = checkpoint(devices.client(EVE));
    for contact in &mut state.pairwise_contacts {
        contact.reads_linked_devices = false;
    }
    let mut eve = launched(state, EVE);
    eve.read_linked_devices();
    devices.enter(EVE, eve);

    let _ = devices.write(BOB, PersonId::Device(member(EVE)), "yes?");
    for (to, item) in devices.undelivered(BOB) {
        if to == EVE {
            let _ = apply(devices.client(EVE), "in", &item.payload);
        }
    }
    let sent = devices.undelivered(EVE);
    let tells_again = sent.iter().any(|(to, _)| *to == BOB);
    assert!(tells_again, "Bob said that he holds the same");
}

#[test]
fn a_contact_told_of_many_made_up_removals_still_hears_the_real_one() {
    let mut devices = alone(&[BOB, LAPTOP, EVE]);
    devices.link(EVE, LAPTOP, EVE);
    let honest = checkpoint(devices.client(EVE));
    let mut said = statement(EVE, &[(EVE, LAPTOP)], &[], &[EVE, LAPTOP]);
    said.removed = (0..417_u64)
        .map(|n| proto::RemovedDevice {
            member_id: [n.to_be_bytes().as_slice(), &[0; 40]].concat(),
            kept_member_ids: Vec::new(),
        })
        .collect();
    claim(&mut devices, EVE, EVE, &said);
    devices.befriend(EVE, BOB);
    assert_eq!(devices.devices_of(BOB, EVE), members(&[EVE, LAPTOP]));

    let mut state = checkpoint(devices.client(EVE));
    state.persons = honest.persons;
    let mut eve = launched(state, EVE);
    eve.read_linked_devices();
    devices.enter(EVE, eve);
    devices.unlink(EVE, LAPTOP, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.devices_of(BOB, EVE), members(&[EVE]));
}

#[test]
fn own_devices_that_heard_opposite_removals_each_keep_the_first() {
    let mut devices = alone(&[PHONE, TABLET, BOB, LAPTOP]);
    devices.link(BOB, LAPTOP, BOB);
    devices.befriend(PHONE, BOB);
    devices.befriend(PHONE, LAPTOP);
    devices.link(PHONE, TABLET, PHONE);
    devices.befriend(TABLET, BOB);
    devices.befriend(TABLET, LAPTOP);
    devices.unlink(PHONE, TABLET, &[]).unwrap();
    devices.unlink(TABLET, PHONE, &[TABLET]).unwrap();
    devices.settle_between(PHONE, BOB);
    devices.settle_between(TABLET, LAPTOP);
    assert_eq!(devices.devices_of(BOB, PHONE), members(&[PHONE]));
    assert_eq!(devices.devices_of(LAPTOP, PHONE), members(&[TABLET]));

    let accepted = proto::ContactDecision {
        kind: proto::ContactDecisionKind::Accepted as i32,
        account: Some(linked_account(PHONE)),
        ..Default::default()
    };
    devices
        .run(BOB, |id| {
            ClientCommand::tell_own_devices(id, "note", accepted, vec![])
        })
        .unwrap();
    devices.settle_between(BOB, LAPTOP);
    assert_eq!(devices.devices_of(LAPTOP, PHONE), members(&[TABLET]));
}
