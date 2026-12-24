// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::BTreeSet;

use super::Answers;
use crate::Error;
use crate::TransactionalOpenMlsStorage;
use crate::directory::{
    LinkedDevices, NewLink, SpokenDevices, consent_transcript, link_transcript, spoken_transcript,
};
use crate::group::GroupId;
use crate::identity::{
    ContactCard, GroupJoinMaterial, IdentityError, IdentityPurpose, LeafSupport, MemberId,
    SecureIdentity, Signature, SigningKeypair, SigningPublicKey,
};

const ALICE: u8 = 1;
const PHONE: u8 = 2;
const TABLET: u8 = 3;
const MALLORY: u8 = 4;
const LAPTOP: u8 = 5;

struct Device(u8);

impl Device {
    fn key(&self, purpose: IdentityPurpose) -> SigningKeypair {
        let salt = u8::from(purpose != IdentityPurpose::Root);
        let mut seed = [salt; 32];
        seed[0] = self.0;
        SigningKeypair::from_seed(&seed)
    }
}

impl SecureIdentity for Device {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(purpose).public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        Ok(self.key(purpose).sign(message))
    }
}

fn root(seed: u8) -> SigningKeypair {
    Device(seed).key(IdentityPurpose::Root)
}

fn id(seed: u8) -> MemberId {
    MemberId::of(&root(seed).public_key())
}

fn card(seed: u8) -> ContactCard {
    let relay = "wss://relay.example/ws".to_owned();
    ContactCard::new(&root(seed).public_key(), "", vec![relay]).unwrap()
}

fn link(from: &LinkedDevices, by: u8, device: u8) -> LinkedDevices {
    let ends = (id(PHONE), id(by), id(device));
    from.with_link(NewLink {
        device_key: root(device).public_key(),
        card: card(device),
        linked_by: ends.1,
        by_linker: root(by).sign(&link_transcript(&ends.0, &ends.1, &ends.2)),
        by_device: root(device).sign(&consent_transcript(&ends.0, &ends.1, &ends.2)),
    })
    .unwrap()
}

fn phone_with(device: u8) -> LinkedDevices {
    let phone = LinkedDevices::first(root(PHONE).public_key(), card(PHONE));
    link(&phone, PHONE, device)
}

fn removed(from: &LinkedDevices, by: u8, device: u8, kept: &[u8]) -> LinkedDevices {
    let kept: BTreeSet<_> = kept.iter().map(|seed| id(*seed)).collect();
    from.without(&id(device), &kept, &id(by)).unwrap().0
}

fn says(seed: u8, devices: &LinkedDevices) -> SpokenDevices {
    let transcript = spoken_transcript(&id(seed), &devices.digest());
    SpokenDevices::signed(devices, id(seed), root(seed).sign(&transcript))
}

/// The answer of a device whose KeyPackage names `person`.
fn naming(seed: u8, person: Option<[u8; 32]>) -> GroupJoinMaterial {
    let alice = root(ALICE).public_key();
    GroupJoinMaterial::issue_with(
        &Device(seed),
        alice,
        alice,
        GroupId::from_bytes([7; 32]),
        [8; 32],
        LeafSupport::Linked(person),
        &mut TransactionalOpenMlsStorage::new(),
    )
    .unwrap()
}

fn linked(seed: u8, devices: &LinkedDevices) -> GroupJoinMaterial {
    naming(seed, Some(devices.account().digest())).with_linked_devices(&says(seed, devices))
}

fn stored(answers: &Answers) -> Answers {
    Answers::read(id(ALICE), None, &answers.encode()).unwrap()
}

#[test]
fn an_answer_whose_key_package_and_statement_differ_is_refused() {
    let both = phone_with(TABLET);
    let person = Some(both.account().digest());
    for answer in [
        naming(MALLORY, person),
        naming(PHONE, person),
        naming(PHONE, None).with_linked_devices(&says(PHONE, &both)),
        naming(PHONE, Some([9; 32])).with_linked_devices(&says(PHONE, &both)),
        naming(MALLORY, person).with_linked_devices(&says(PHONE, &both)),
    ] {
        let mut answers = Answers::read(id(ALICE), None, &[]).unwrap();
        assert!(matches!(answers.take(answer), Err(Error::InvalidSignature)));
        assert!(answers.encode().is_empty());
    }
}

fn taken(all: impl IntoIterator<Item = GroupJoinMaterial>) -> Answers {
    let mut answers = Answers::read(id(ALICE), None, &[]).unwrap();
    for answer in all {
        answers.take(answer).unwrap();
    }
    stored(&answers)
}

#[test]
fn answers_that_do_not_fit_together_count_for_neither_until_one_changes() {
    let both = phone_with(TABLET);
    let mut answers = taken([naming(PHONE, None), linked(TABLET, &both)]);
    assert!(!answers.has(&id(PHONE)) && !answers.has(&id(TABLET)));
    answers.take(linked(PHONE, &both)).unwrap();
    assert!(answers.has(&id(PHONE)) && answers.has(&id(TABLET)));
}

#[test]
fn an_answer_has_to_fit_what_the_upgrading_device_says_of_its_own_person() {
    let both = phone_with(TABLET);
    let read = |own: Option<&LinkedDevices>, answer: GroupJoinMaterial| {
        Answers::read(id(PHONE), own, &[answer.encode()]).unwrap()
    };
    let without = removed(&both, TABLET, PHONE, &[TABLET]);
    for (own, answer) in [
        (Some(&both), naming(TABLET, None)),
        (None, linked(TABLET, &both)),
        (Some(&both), linked(TABLET, &without)),
    ] {
        let answers = read(own, answer);
        assert!(!answers.has(&id(TABLET)) && !answers.is_removed(&id(TABLET)));
        assert!(!answers.is_removed(&id(PHONE)));
    }
    assert!(read(Some(&both), linked(TABLET, &both)).has(&id(TABLET)));
}

#[test]
fn someone_who_left_says_nothing_about_the_others() {
    let mut answers = taken([naming(PHONE, None), linked(TABLET, &phone_with(TABLET))]);
    answers.retain_members(|member| *member == id(PHONE));
    assert!(answers.has(&id(PHONE)));
}

#[test]
fn devices_that_no_statement_names_together_do_not_count_yet() {
    let both = phone_with(TABLET);
    let other = phone_with(LAPTOP);
    let mut answers = taken([linked(TABLET, &both), linked(LAPTOP, &other)]);
    assert!(!answers.has(&id(TABLET)) && !answers.has(&id(LAPTOP)));
    answers
        .take(linked(PHONE, &link(&both, PHONE, LAPTOP)))
        .unwrap();
    assert!(
        [PHONE, TABLET, LAPTOP]
            .iter()
            .all(|seed| answers.has(&id(*seed)))
    );
}

#[test]
fn of_two_devices_that_removed_each_other_neither_is_left_out_unseen() {
    let both = phone_with(TABLET);
    let answers = taken([
        linked(PHONE, &removed(&both, PHONE, TABLET, &[])),
        linked(TABLET, &removed(&both, TABLET, PHONE, &[TABLET])),
    ]);
    for seed in [PHONE, TABLET] {
        assert!(!answers.is_removed(&id(seed)) && !answers.has(&id(seed)));
    }
}

#[test]
fn a_device_that_its_person_removed_is_left_out() {
    let both = phone_with(TABLET);
    let without = removed(&both, PHONE, TABLET, &[]);
    let mut answers = Answers::read(id(ALICE), None, &[]).unwrap();
    answers.take(linked(PHONE, &without)).unwrap();
    answers.take(linked(TABLET, &both)).unwrap();
    assert!(answers.is_removed(&id(TABLET)));
    assert!(answers.has(&id(PHONE)) && !answers.is_removed(&id(PHONE)));
}

#[test]
fn a_removal_shuts_out_nobody_who_says_they_are_someone_else() {
    let without = removed(&phone_with(MALLORY), PHONE, MALLORY, &[]);
    let mut answers = Answers::read(id(ALICE), None, &[]).unwrap();
    answers.take(naming(MALLORY, None)).unwrap();
    answers.take(linked(PHONE, &without)).unwrap();
    assert!(answers.has(&id(MALLORY)) && !answers.is_removed(&id(MALLORY)));
}
