// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::BTreeSet;

use super::persons_tests::{after, keys, leaves, root, root_key, sync};
use super::*;
use crate::directory::{
    DeviceEvidence, LinkedDevices, NewLink, PersonId, SpokenDevices, consent_transcript,
    link_transcript, spoken_transcript,
};
use crate::group::{CoordinatorBinding, GroupAction, GroupId};
use crate::identity::{ContactCard, MemberId};

const ADA: u8 = 1;
const ADA_TABLET: u8 = 2;
const BEN: u8 = 3;
const BEN_TABLET: u8 = 4;
const BEN_LAPTOP: u8 = 5;
const EVE: u8 = 6;

fn id(seed: u8) -> MemberId {
    MemberId::of(&root(seed))
}

fn linked_person(seed: u8) -> PersonId {
    PersonId::of_linked(&id(seed))
}

fn card(seed: u8) -> ContactCard {
    ContactCard::new(&root(seed), "", vec!["wss://relay.example/ws".into()]).unwrap()
}

/// The devices of the person whose first device is `first`, each with the one
/// that linked it.
fn linked(first: u8, links: &[(u8, u8)]) -> LinkedDevices {
    let start = LinkedDevices::first(root(first), card(first));
    links.iter().fold(start, |linked, (by, device)| {
        let ends = (id(first), id(*by), id(*device));
        linked
            .with_link(NewLink {
                device_key: root(*device),
                card: card(*device),
                linked_by: ends.1,
                by_linker: root_key(*by).sign(&link_transcript(&ends.0, &ends.1, &ends.2)),
                by_device: root_key(*device).sign(&consent_transcript(&ends.0, &ends.1, &ends.2)),
            })
            .unwrap()
    })
}

fn without(linked: &LinkedDevices, by: u8, gone: u8) -> LinkedDevices {
    linked
        .without(&id(gone), &BTreeSet::new(), &id(by))
        .unwrap()
        .0
}

fn said(by: u8, linked: &LinkedDevices) -> DeviceEvidence {
    let transcript = spoken_transcript(&id(by), &linked.digest());
    let said = SpokenDevices::signed(linked, id(by), root_key(by).sign(&transcript));
    let read = DeviceEvidence::Linked(Box::new(said)).to_proto();
    DeviceEvidence::read_linked(&read).unwrap()
}

/// Ada, who made the group, Ben and Eve, with one device each.
fn group() -> PigeonGroupPolicy {
    PigeonGroupPolicy::new(
        GroupId::from_bytes([7; 32]),
        root(ADA),
        keys(&[ADA, BEN, EVE]),
        "Book club",
        "wss://relay.example/ws",
        CoordinatorBinding::new([8; 32], root(99)),
    )
    .unwrap()
    .of_persons(crate::directory::LINKED_DIRECTORY, &[])
    .unwrap()
}

fn ids(seeds: &[u8]) -> BTreeSet<MemberId> {
    seeds.iter().map(|seed| id(*seed)).collect()
}

#[test]
fn a_linked_device_joins_as_the_person_who_is_here() {
    let both = said(BEN, &linked(BEN, &[(BEN, BEN_TABLET)]));
    let policy = after(&group(), &sync(ADA, both, &[BEN_TABLET]));
    assert_eq!(policy.person_of(root(BEN)), Some(linked_person(BEN)));
    assert_eq!(policy.person_of(root(BEN_TABLET)), Some(linked_person(BEN)));
    assert_eq!(policy.persons().unwrap().iter().count(), 3);
}

#[test]
fn no_one_adds_a_device_that_the_persons_own_did_not_link() {
    let alone = said(BEN, &linked(BEN, &[]));
    assert!(group().apply(&sync(ADA, alone, &[BEN_TABLET])).is_err());
    let both = said(BEN, &linked(BEN, &[(BEN, BEN_TABLET)]));
    assert!(group().apply(&sync(ADA, both, &[BEN_LAPTOP])).is_err());
}

#[test]
fn the_owner_stays_the_owner_when_the_first_device_goes() {
    let both = linked(ADA, &[(ADA, ADA_TABLET)]);
    let left = said(ADA_TABLET, &without(&both, ADA_TABLET, ADA));
    let policy = after(&group(), &sync(ADA, said(ADA, &both), &[ADA_TABLET]));
    let policy = after(&policy, &sync(ADA_TABLET, left, &[]));
    assert_eq!(leaves(&policy), ids(&[ADA_TABLET, BEN, EVE]));
    assert_eq!(policy.persons().unwrap().owner(), linked_person(ADA));
    assert!(policy.is_admin(root(ADA_TABLET)));
}

#[test]
fn a_member_takes_out_a_lost_owner_whose_other_device_never_joined() {
    let both = linked(ADA, &[(ADA, ADA_TABLET)]);
    let left = said(ADA_TABLET, &without(&both, ADA_TABLET, ADA));
    let drop_from = |policy: &PigeonGroupPolicy, evidence: Vec<DeviceEvidence>| {
        policy.apply(&GroupAction::DropLostAdmins {
            actor: root(BEN),
            evidence,
            coordination_id: [9; 32],
        })
    };
    assert!(drop_from(&group(), vec![said(ADA, &both)]).is_err());
    assert!(drop_from(&group(), Vec::new()).is_err());

    let evidence = vec![left.clone()];
    let (next, event) = drop_from(&group(), evidence.clone()).unwrap();
    group().validate_event(&next, &event, &evidence).unwrap();
    assert_eq!(leaves(&next), ids(&[BEN, EVE]));
    assert_eq!(next.persons().unwrap().owner(), linked_person(ADA));
    let back = after(&next, &sync(BEN, left, &[ADA_TABLET]));
    assert!(back.is_admin(root(ADA_TABLET)));
}

#[test]
fn a_word_of_a_removed_device_changes_nothing() {
    let both = linked(BEN, &[(BEN, BEN_TABLET)]);
    let policy = after(&group(), &sync(ADA, said(BEN, &both), &[BEN_TABLET]));
    let left = said(BEN_TABLET, &without(&both, BEN_TABLET, BEN));
    let policy = after(&policy, &sync(ADA, left, &[]));
    assert_eq!(leaves(&policy), ids(&[ADA, BEN_TABLET, EVE]));

    let lost = without(&both, BEN, BEN_TABLET);
    assert!(policy.apply(&sync(ADA, said(BEN, &lost), &[])).is_err());
    assert!(policy.apply(&sync(ADA, said(BEN, &both), &[BEN])).is_err());
    let more = linked(BEN, &[(BEN, BEN_TABLET), (BEN, BEN_LAPTOP)]);
    let refused = policy.apply(&sync(ADA, said(BEN_LAPTOP, &more), &[BEN_LAPTOP]));
    assert!(refused.is_err());
}

#[test]
fn a_removed_device_stays_out_as_someone_elses() {
    let both = linked(BEN, &[(BEN, BEN_TABLET)]);
    let policy = after(&group(), &sync(ADA, said(BEN, &both), &[BEN_TABLET]));
    let left = said(BEN_TABLET, &without(&both, BEN_TABLET, BEN));
    let policy = after(&policy, &sync(ADA, left, &[]));

    let as_eves = said(EVE, &linked(EVE, &[(EVE, BEN)]));
    assert!(policy.apply(&sync(ADA, as_eves, &[BEN])).is_err());
}

#[test]
fn a_removal_without_a_link_shuts_no_stranger_out() {
    let claim = without(&linked(EVE, &[(EVE, BEN_LAPTOP)]), EVE, BEN_LAPTOP);
    let policy = after(&group(), &sync(ADA, said(EVE, &claim), &[]));
    assert!(!policy.persons().unwrap().is_former(&id(BEN_LAPTOP)));

    let add = GroupAction::AddPersons {
        actor: root(ADA),
        evidence: Vec::new(),
        member_keys: keys(&[BEN_LAPTOP]),
    };
    let policy = after(&policy, &add);
    assert_eq!(leaves(&policy), ids(&[ADA, BEN, EVE, BEN_LAPTOP]));
}
