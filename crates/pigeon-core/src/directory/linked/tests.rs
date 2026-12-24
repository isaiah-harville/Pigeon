// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{BTreeMap, BTreeSet};

use prost::Message;

use super::{
    LinkError, LinkedDevices, MAX_HELD_DEVICES, MAX_HELD_LINKS, MAX_REMOVED, NewLink,
    SpokenDevices, consent_transcript, link_transcript, person_named_by, remember_spoken,
    remember_spoken_in_group, spoken_transcript,
};
use crate::identity::{ContactCard, MemberId, SigningKeypair};
use crate::wire::{MAX_CONTACT_CARD_BYTES, MAX_LINKED_DEVICES_BYTES, MEMBER_ID_BYTES, proto};

const A: u8 = 1;
const B: u8 = 2;
const C: u8 = 3;
const D: u8 = 4;

fn key(seed: u8) -> SigningKeypair {
    SigningKeypair::from_seed(&[seed; 32])
}

fn id(seed: u8) -> MemberId {
    MemberId::of(&key(seed).public_key())
}

fn ids(seeds: &[u8]) -> BTreeSet<MemberId> {
    seeds.iter().map(|seed| id(*seed)).collect()
}

fn card(seed: u8) -> ContactCard {
    let relay = "wss://relay.example/ws".to_owned();
    ContactCard::new(&key(seed).public_key(), format!("{seed}"), vec![relay]).unwrap()
}

fn alone() -> LinkedDevices {
    LinkedDevices::first(key(A).public_key(), card(A))
}

fn new_link(by: u8, device: u8) -> NewLink {
    let (first, linker, linked) = (id(A), id(by), id(device));
    NewLink {
        device_key: key(device).public_key(),
        card: card(device),
        linked_by: linker,
        by_linker: key(by).sign(&link_transcript(&first, &linker, &linked)),
        by_device: key(device).sign(&consent_transcript(&first, &linker, &linked)),
    }
}

fn link(from: &LinkedDevices, by: u8, device: u8) -> LinkedDevices {
    from.with_link(new_link(by, device)).unwrap()
}

fn remove(from: &LinkedDevices, by: u8, device: u8, keep: &[u8]) -> LinkedDevices {
    from.without(&id(device), &ids(keep), &id(by)).unwrap().0
}

#[test]
fn merging_does_not_depend_on_the_order_or_on_repeats() {
    let both = link(&link(&alone(), A, B), B, C);
    let one = link(&both, A, D);
    let other = remove(&both, A, B, &[C]);
    let forth = one.merged(&other, &id(A));
    let back = other.merged(&one, &id(A));
    assert_eq!(forth.digest(), back.digest());
    assert_eq!(forth.current(), ids(&[A, C, D]));
    assert_eq!(forth.merged(&one, &id(A)), forth);
    assert_eq!(forth.merged(&both, &id(A)).digest(), forth.digest());
}

#[test]
fn a_link_a_remover_had_not_seen_does_not_stand() {
    let before = link(&alone(), A, B);
    let removed = remove(&before, A, B, &[]);
    let rogue = link(&before, B, C);
    let after = removed.merged(&rogue, &id(A));
    assert_eq!(after.current(), ids(&[A]));
    assert!(!removed.takes_word_of(&id(B), &rogue));
    assert!(!removed.takes_word_of(&id(C), &rogue));
}

#[test]
fn a_device_two_others_disagree_on_goes_and_can_be_linked_again() {
    let behind = link(&link(&alone(), A, B), A, C);
    let kept = remove(&link(&behind, B, D), A, B, &[D]);
    let dropped = remove(&behind, C, B, &[]);
    let after = kept.merged(&dropped, &id(C));
    assert_eq!(after.current(), ids(&[A, C]));
    assert_eq!(link(&after, C, D).current(), ids(&[A, C, D]));
}

#[test]
fn a_removed_device_cannot_be_linked_again() {
    let removed = remove(&link(&alone(), A, B), A, B, &[]);
    let refused = removed.with_link(new_link(A, B)).map(|_| ());
    assert_eq!(refused, Err(LinkError::WasRemoved));
}

#[test]
fn an_older_statement_with_a_link_brings_no_removed_device_back() {
    let before = link(&alone(), A, B);
    let removed = remove(&before, B, A, &[]);
    assert_eq!(removed.current(), ids(&[B]));
    assert_eq!(removed.merged(&before, &id(B)).current(), ids(&[B]));
}

#[test]
fn both_signatures_of_a_link_are_checked() {
    let honest = link(&alone(), A, B).to_proto();
    assert!(LinkedDevices::verify(&honest).is_ok());
    for swap in [true, false] {
        let mut forged = honest.clone();
        let link = &mut forged.links[0];
        if swap {
            link.link_signature = link.consent_signature.clone();
        } else {
            link.consent_signature = link.link_signature.clone();
        }
        assert_eq!(LinkedDevices::verify(&forged), Err(LinkError::BadSignature));
    }
}

#[test]
fn a_signature_for_another_person_does_not_count() {
    let mut said = link(&alone(), A, B).to_proto();
    let mut theirs = LinkedDevices::first(key(D).public_key(), card(D)).to_proto();
    said.links[0].linked_by = id(D).as_bytes().to_vec();
    theirs.links = said.links;
    theirs.contact_cards = vec![card(B).encode(), card(D).encode()];
    theirs
        .contact_cards
        .sort_by_key(|encoded| ContactCard::decode(encoded).unwrap().member_id());
    assert_eq!(LinkedDevices::verify(&theirs), Err(LinkError::BadSignature));
}

#[test]
fn a_card_that_routes_to_another_mailbox_is_refused() {
    let mut said = link(&alone(), A, B).to_proto();
    for encoded in &mut said.contact_cards {
        let mut card = crate::wire::proto::ContactCard::decode(encoded.as_slice()).unwrap();
        card.mailbox_address = card_mailbox(C);
        *encoded = card.encode_to_vec();
    }
    assert!(matches!(
        LinkedDevices::verify(&said),
        Err(LinkError::Malformed(_))
    ));
}

fn card_mailbox(seed: u8) -> Vec<u8> {
    card(seed).mailbox_address().to_vec()
}

#[test]
fn linking_stops_at_eight_devices_and_removing_makes_room() {
    let mut devices = alone();
    for seed in 2..=8 {
        devices = link(&devices, A, seed);
    }
    let refused = devices.with_link(new_link(A, 9)).map(|_| ());
    assert_eq!(refused, Err(LinkError::TooManyDevices));
    assert_eq!(link(&remove(&devices, A, B, &[]), A, 9).current().len(), 8);
}

#[test]
fn too_many_links_at_once_still_leave_the_removals() {
    let mut held = alone();
    let mut said = alone();
    for seed in 2..=8 {
        held = link(&held, A, seed);
        said = link(&said, A, if seed == B { B } else { seed + 10 });
    }
    let said = remove(&said, A, B, &[]);
    let after = held.merged(&said, &id(A));
    assert_eq!(after.current(), ids(&[A, 3, 4, 5, 6, 7, 8]));
}

fn unknown(count: usize) -> BTreeMap<MemberId, BTreeSet<MemberId>> {
    let ids = (0..count).map(|n| {
        let mut bytes = [0; 48];
        bytes[..8].copy_from_slice(&n.to_be_bytes());
        (MemberId::from_bytes(&bytes).unwrap(), BTreeSet::new())
    });
    ids.collect()
}

#[test]
fn made_up_removals_leave_room_for_every_device_that_is_held() {
    let honest = link(&link(&alone(), A, B), A, C);
    let mut said = honest.clone();
    said.graph.removed = unknown(MAX_REMOVED);
    let said = LinkedDevices::verify(&said.to_proto()).unwrap();
    let held = said.heard_first();
    assert_eq!(held.current(), ids(&[A, B, C]));

    let after = held.merged(&remove(&honest, A, B, &[]), &id(A));
    let after = after.merged(&remove(&honest, A, C, &[]), &id(A));
    assert_eq!(after.current(), ids(&[A]));
    assert!(LinkedDevices::from_stored(&after.encode()).is_ok());
    let with_another = after.merged(&link(&alone(), A, D), &id(A));
    assert_eq!(with_another.current(), ids(&[A]));
}

fn spoken(devices: &LinkedDevices, by: u8) -> SpokenDevices {
    let signature = key(by).sign(&spoken_transcript(&id(by), &devices.digest()));
    SpokenDevices::heard(devices, id(by), &key(by).public_key(), &signature.to_vec())
        .unwrap()
        .unwrap()
}

#[test]
fn a_statement_counts_only_with_its_devices_signature_of_those_devices() {
    let both = link(&alone(), A, B);
    let signature = key(B).sign(&spoken_transcript(&id(B), &both.digest()));
    let heard = |devices: &LinkedDevices, by: u8, key_of: u8| {
        SpokenDevices::heard(
            devices,
            id(by),
            &key(key_of).public_key(),
            &signature.to_vec(),
        )
        .map(|spoken| spoken.is_some())
    };
    assert_eq!(heard(&both, B, B), Ok(true));
    assert_eq!(heard(&alone(), B, B), Err(LinkError::BadSignature));
    assert_eq!(heard(&both, A, A), Err(LinkError::BadSignature));
    assert_eq!(heard(&both, A, B), Err(LinkError::BadSignature));
}

#[test]
fn a_removed_device_says_so_to_nobody_but_the_one_it_talks_to() {
    let removed = remove(&link(&alone(), A, B), A, B, &[]);
    let signature = key(B).sign(&spoken_transcript(&id(B), &removed.digest()));
    let heard =
        SpokenDevices::heard(&removed, id(B), &key(B).public_key(), &signature.to_vec()).unwrap();
    assert!(heard.is_none());
}

#[test]
fn only_statements_that_add_something_are_kept() {
    let both = link(&alone(), A, B);
    let with_third = link(&both, A, C);
    let with_fourth = link(&both, B, D);
    let mut kept = Vec::new();
    for new in [
        spoken(&both, A),
        spoken(&with_third, A),
        spoken(&with_third, A),
        spoken(&with_fourth, B),
    ] {
        remember_spoken(&mut kept, new);
    }
    assert_eq!(kept, [spoken(&with_third, A), spoken(&with_fourth, B)]);

    let all = with_third.merged(&with_fourth, &id(B));
    remember_spoken(&mut kept, spoken(&all, B));
    assert_eq!(kept, [spoken(&all, B)]);
}

#[test]
fn a_flood_from_one_device_pushes_out_nothing_that_another_said() {
    let both = link(&alone(), A, B);
    let removed = remove(&both, A, B, &[]);
    let mut kept = vec![spoken(&removed, A)];
    let mut keep = |new| remember_spoken_in_group(&mut kept, new, |_| true);
    for other in [C, D, 5, 6, 7] {
        keep(spoken(&link(&both, B, other), B));
    }
    keep(spoken(&both, A));
    assert!(kept.contains(&spoken(&removed, A)));
    assert!(kept.len() <= 5);
}

#[test]
fn a_stored_statement_reads_back_with_and_without_its_devices() {
    let both = link(&alone(), A, B);
    let said = spoken(&both, B);
    for held in [both.clone(), link(&both, A, C)] {
        let stored = said.to_stored(&held);
        assert_eq!(stored.devices.is_none(), held == both);
        assert_eq!(SpokenDevices::from_stored(&stored, &held), Ok(said.clone()));
    }
}

#[test]
fn a_devices_word_names_its_person_only_with_its_own_signature() {
    let both = link(&alone(), A, B);
    let word = spoken(&both, B).device_word();
    let named = |word: &_, by: u8| person_named_by(word, &key(by).public_key());
    assert_eq!(named(&word, B), Ok(id(A)));
    assert_eq!(named(&word, C), Err(LinkError::NotCurrent));

    let renamed = proto::DeviceWord {
        said_by: id(A).as_bytes().to_vec(),
        ..word.clone()
    };
    assert_eq!(named(&renamed, A), Err(LinkError::BadSignature));
    let more = spoken(&link(&both, A, C), B).device_word();
    let mixed = proto::DeviceWord {
        links: more.links,
        ..word
    };
    assert_eq!(named(&mixed, B), Err(LinkError::BadSignature));
}

#[test]
fn a_link_that_no_device_needs_is_refused() {
    let mut said = link(&alone(), A, B);
    said = said
        .with_unchecked(new_link(C, D))
        .with_unchecked(new_link(D, C));
    let refused = LinkedDevices::verify(&said.to_proto()).map(|_| ());
    assert!(matches!(refused, Err(LinkError::Malformed(_))));
}

#[test]
fn what_devices_that_removed_each_other_say_does_not_go_together() {
    let both = link(&alone(), A, B);
    let first = remove(&both, A, B, &[]);
    let second = remove(&both, B, A, &[B]);
    assert!(!first.agrees_with(&second));
    assert!(!second.agrees_with(&first));
    assert!(first.agrees_with(&both));
    assert!(both.agrees_with(&second));
}

#[test]
fn the_largest_statement_fits_one_relay_entry() {
    let mut largest = alone();
    for seed in 2..=(MAX_HELD_LINKS as u8 + 1) {
        let by = seed - 1;
        largest = largest.with_unchecked(new_link(by, seed));
    }
    largest.graph.removed = unknown(MAX_REMOVED);
    largest.cards.clear();
    let framing = 4;
    let cards = MAX_HELD_DEVICES * (MAX_CONTACT_CARD_BYTES + framing);
    let kept = MAX_HELD_DEVICES * (MEMBER_ID_BYTES + framing);
    let size = largest.encode().len() + cards + kept;
    assert!(size <= MAX_LINKED_DEVICES_BYTES, "{size}");
}

impl LinkedDevices {
    fn with_unchecked(mut self, new: NewLink) -> Self {
        let edge = super::Edge {
            device: MemberId::of(&new.device_key),
            linked_by: new.linked_by,
        };
        let link = super::Link {
            device_key: new.device_key,
            by_linker: new.by_linker,
            by_device: new.by_device,
        };
        self.graph.links.insert(edge, link);
        self
    }
}
