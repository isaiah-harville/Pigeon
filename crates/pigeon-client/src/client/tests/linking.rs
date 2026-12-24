// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking devices of an app that has no accounts (ADR 0023).

use pigeon_core::{MemberId, PersonId};

use super::devices::Devices;
use super::*;
use crate::client::{LinkStep, PendingLink};
use crate::event::{OwnAction, PersonEvent};

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;
const LAPTOP: usize = 3;

/// Alice's phone, Bob, whom she met in person, and two more devices of hers.
fn world() -> Devices {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice", "Alice"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.forget_events();
    devices
}

impl Devices {
    pub(super) fn read_linked(&mut self) {
        for index in 0..self.len() {
            self.at(index).read_linked_devices().unwrap();
        }
    }

    pub(super) fn member(&mut self, index: usize) -> MemberId {
        self.at(index).member_id()
    }

    pub(super) fn pending(&mut self, index: usize) -> Option<PendingLink> {
        self.at(index).pending_link().unwrap()
    }

    pub(super) fn step(&mut self, index: usize) -> Option<LinkStep> {
        self.pending(index).map(|pending| pending.step)
    }

    pub(super) fn scan(&mut self, old: usize, new: usize) {
        let offer = self.at(new).offer_link().unwrap();
        self.at(old).scan_link(&offer.text).unwrap();
        self.settle_among(&[old, new]);
    }

    pub(super) fn shown_code(&mut self, old: usize) -> String {
        match self.step(old) {
            Some(LinkStep::ShowCode(code)) => code,
            other => panic!("no code: {other:?}"),
        }
    }

    /// Up to the prompt on `old`.
    pub(super) fn agree(&mut self, old: usize, new: usize) {
        self.scan(old, new);
        let code = self.shown_code(old);
        self.at(new).enter_link_code(&code).unwrap();
        self.settle_among(&[old, new]);
    }

    pub(super) fn link(&mut self, old: usize, new: usize) {
        self.agree(old, new);
        let device = self.member(new);
        self.at(old).confirm_link(&device).unwrap();
        self.settle();
    }

    pub(super) fn linked(&mut self, index: usize) -> Vec<MemberId> {
        let linked = self.at(index).linked_devices().unwrap();
        linked.into_iter().map(|device| device.device).collect()
    }

    fn members(&mut self, indices: &[usize]) -> Vec<MemberId> {
        indices.iter().map(|index| self.member(*index)).collect()
    }
}

fn own_texts(events: &[EventBody]) -> Vec<&str> {
    let mut texts = Vec::new();
    for event in events {
        if let EventBody::Person(PersonEvent::OwnDevice {
            action: OwnAction::Message { text, .. },
            ..
        }) = event
        {
            texts.push(text.as_str());
        }
    }
    texts
}

#[test]
fn a_linked_device_gets_new_messages_and_copies_and_knows_the_contacts() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    let both = devices.members(&[PHONE, TABLET]);
    assert_eq!(devices.linked(PHONE), both);
    assert_eq!(devices.linked(TABLET), both);
    assert_eq!(devices.pending(PHONE), None);
    assert_eq!(devices.pending(TABLET), None);
    assert!(devices.at(TABLET).account().unwrap().is_none());

    let alice = devices.at(BOB).resolve("alice").unwrap();
    devices.at(BOB).send_text(&alice, "hi both").unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(PHONE)), ["hi both"]);
    assert_eq!(texts(&devices.events(TABLET)), ["hi both"]);

    let bob = devices.at(TABLET).resolve("bob").unwrap();
    assert_eq!(bob.trust, TrustLevel::Unverified);
    devices
        .at(TABLET)
        .send_text(&bob, "from the tablet")
        .unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(BOB)), ["from the tablet"]);
    assert_eq!(own_texts(&devices.events(PHONE)), ["from the tablet"]);
}

#[test]
fn a_contact_sees_the_new_device_and_the_person_is_verified_no_more() {
    let mut devices = world();
    let (phone, tablet) = (devices.id(PHONE), devices.id(TABLET));
    let alone = devices.at(BOB).resolve("alice").unwrap();
    assert_eq!(alone.trust, TrustLevel::VerifiedInPerson);
    devices.link(PHONE, TABLET);

    let events = devices.events(BOB);
    let renamed: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EventBody::Person(PersonEvent::ConversationRenamed { from, .. }) => Some(from),
            _ => None,
        })
        .collect();
    assert!(renamed.contains(&&phone));
    let added: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            EventBody::Person(PersonEvent::DevicesChanged { change, .. }) => Some(&change.added),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(added, [&tablet]);
    assert!(!events.iter().any(|event| matches!(
        event,
        EventBody::Person(PersonEvent::DeviceListWanted { .. })
    )));

    let bob = devices.at(BOB);
    let contact = |id: &str| bob.directory.contact(id).unwrap().clone();
    assert_eq!(contact(&phone).trust, TrustLevel::VerifiedInPerson);
    assert_eq!(contact(&tablet).trust, TrustLevel::Unverified);
    let person = contact(&phone).person_id().unwrap();
    assert!(!bob.is_verified(&person).unwrap());
    bob.mark_verified(&tablet).unwrap();
    assert!(bob.is_verified(&person).unwrap());
    let phone = bob.directory.contact(&phone).unwrap().clone();
    assert!(bob.lists_to_refresh(&phone).unwrap().is_empty());
}

#[test]
fn nothing_is_linked_before_the_code_is_typed_and_the_user_confirms() {
    let mut devices = world();
    devices.scan(PHONE, TABLET);
    let tablet = devices.member(TABLET);
    let code = devices.shown_code(PHONE);
    assert_eq!(devices.step(TABLET), Some(LinkStep::EnterCode));
    assert!(devices.at(PHONE).confirm_link(&tablet).is_err());

    devices
        .at(TABLET)
        .enter_link_code(&code.replace(' ', ""))
        .unwrap();
    assert_eq!(devices.step(TABLET), Some(LinkStep::Finishing));
    devices.settle();
    assert_eq!(devices.step(PHONE), Some(LinkStep::Confirm));
    assert!(devices.linked(PHONE).is_empty());
    assert!(devices.linked(TABLET).is_empty());
    let laptop = devices.member(LAPTOP);
    assert!(devices.at(PHONE).confirm_link(&laptop).is_err());

    devices.at(PHONE).confirm_link(&tablet).unwrap();
    devices.settle();
    assert_eq!(devices.linked(TABLET).len(), 2);
    assert_eq!(devices.pending(PHONE), None);
}

#[test]
fn a_device_that_is_not_linked_yet_learns_nothing_and_leaves_no_chat() {
    let mut devices = world();
    devices.link(PHONE, LAPTOP);
    devices.agree(PHONE, TABLET);
    let phone = devices.member(PHONE);
    let seen = devices.at(TABLET).core.person(&PersonId::of_linked(&phone));
    assert_eq!(seen.unwrap(), None);
    assert!(devices.at(TABLET).contacts().is_empty());

    devices.at(PHONE).cancel_link().unwrap();
    devices.settle();
    for index in [PHONE, TABLET] {
        assert_eq!(devices.pending(index), None);
    }
    let tablet = devices.member(TABLET);
    assert!(!devices.linked(PHONE).contains(&tablet));
    assert_eq!(devices.linked(TABLET), []);
    assert_eq!(devices.at(PHONE).core_relationship(&tablet).unwrap(), None);
    assert_eq!(devices.at(TABLET).core_relationship(&phone).unwrap(), None);

    devices.link(PHONE, TABLET);
    assert_eq!(devices.linked(TABLET).len(), 3);
}

#[test]
fn cancelling_on_the_new_device_holds_even_when_the_other_confirms() {
    let mut devices = world();
    devices.agree(PHONE, TABLET);
    let tablet = devices.member(TABLET);
    devices.at(TABLET).cancel_link().unwrap();
    devices.at(PHONE).confirm_link(&tablet).unwrap();
    devices.settle();

    assert!(devices.linked(TABLET).is_empty());
    assert_eq!(devices.at(TABLET).core.own_account().unwrap(), None);
    assert_eq!(devices.pending(TABLET), None);
    assert!(devices.linked(PHONE).contains(&tablet));
    let offer = devices.at(TABLET).offer_link().unwrap();
    let again = devices.at(PHONE).scan_link(&offer.text);
    assert!(matches!(again, Err(ClientError::NotAllowed(_))));
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    devices.settle();
    let phone = devices.member(PHONE);
    assert_eq!(devices.linked(PHONE), [phone]);
}

#[test]
fn a_photo_of_the_code_gets_nobody_linked() {
    let mut devices = world();
    let offer = devices.at(TABLET).offer_link().unwrap();
    devices.at(BOB).scan_link(&offer.text).unwrap();
    devices.settle_among(&[BOB, TABLET]);
    devices.at(PHONE).scan_link(&offer.text).unwrap();
    devices.settle();

    assert_eq!(devices.step(PHONE), Some(LinkStep::Connecting));
    let shown_to_the_thief = devices.shown_code(BOB);
    for left in [2, 1, 0] {
        let wrong = devices.at(TABLET).enter_link_code("1111 2222 3333");
        assert!(wrong.is_err());
        assert_eq!(devices.pending(TABLET).is_some(), left > 0);
    }
    assert!(
        devices
            .at(TABLET)
            .enter_link_code(&shown_to_the_thief)
            .is_err()
    );
    let tablet = devices.member(TABLET);
    assert!(devices.at(BOB).confirm_link(&tablet).is_err());
    devices.settle();
    assert_eq!(devices.pending(BOB), None);
}

#[test]
fn only_a_link_code_can_be_scanned_and_it_is_no_contact_card() {
    let mut devices = world();
    let offer = devices.at(TABLET).offer_link().unwrap();
    assert!(!format!("{:?}", devices.pending(TABLET)).contains(&offer.text));
    assert!(devices.at(BOB).add_contact(&offer.text, true).is_err());
    assert!(!offer.text.contains(':'));
    let card = devices.at(TABLET).card().unwrap();
    for text in [
        card::qr_payload(&card),
        card::share_link(&card),
        String::new(),
        "pigeon-link 1 ".into(),
        format!("{}A", offer.text),
    ] {
        assert!(devices.at(PHONE).scan_link(&text).is_err(), "{text}");
    }
    assert!(devices.at(TABLET).scan_link(&offer.text).is_err());
}

#[test]
fn a_link_ends_when_its_time_is_up_or_the_app_restarts() {
    let mut devices = world();
    devices.scan(PHONE, TABLET);
    for index in [PHONE, TABLET] {
        devices.at(index).link_time_is_up();
        assert_eq!(devices.pending(index), None);
    }
    devices.settle();
    assert_eq!(devices.linked(PHONE), []);

    devices.scan(PHONE, TABLET);
    devices.reopen_alone(TABLET);
    assert_eq!(devices.pending(TABLET), None);
    devices.settle();
    assert_eq!(devices.pending(PHONE), None);
}

#[test]
fn a_device_that_agreed_is_linked_after_a_restart_too() {
    let mut devices = world();
    devices.agree(PHONE, TABLET);
    devices.reopen_alone(TABLET);
    devices.at(TABLET).link_time_is_up();
    assert_eq!(devices.step(TABLET), Some(LinkStep::Finishing));
    let tablet = devices.member(TABLET);
    devices.at(PHONE).confirm_link(&tablet).unwrap();
    devices.reopen_alone(PHONE);
    devices.settle();
    assert_eq!(devices.linked(TABLET).len(), 2);
    assert!(devices.at(TABLET).resolve("bob").is_ok());
}

#[test]
fn a_removed_device_gets_nothing_more_and_cannot_come_back() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    devices.link(TABLET, LAPTOP);
    let (tablet, laptop) = (devices.member(TABLET), devices.member(LAPTOP));
    let alice = devices.at(BOB).resolve("alice").unwrap();
    devices.at(BOB).send_text(&alice, "before").unwrap();
    devices.settle();
    let linker = devices.at(PHONE).linked_devices().unwrap();
    assert_eq!(linker[2].linked_by, Some(tablet));

    let unlinked = devices.at(PHONE).unlink_device(&tablet, &[laptop]).unwrap();
    assert_eq!(unlinked.devices, [tablet]);
    assert!(unlinked.not_told.is_empty());
    devices.settle();
    devices.forget_events();
    assert!(devices.linked(TABLET).is_empty());
    let left = devices.members(&[PHONE, LAPTOP]);
    assert_eq!(devices.linked(LAPTOP), left);

    devices.at(BOB).send_text(&alice, "after").unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(PHONE)), ["after"]);
    assert_eq!(texts(&devices.events(LAPTOP)), ["after"]);
    assert!(texts(&devices.events(TABLET)).is_empty());
    assert!(devices.at(TABLET).offer_link().is_err());
}

#[test]
fn a_device_can_remove_itself() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    let tablet = devices.member(TABLET);
    devices.at(TABLET).unlink_device(&tablet, &[]).unwrap();
    assert!(devices.linked(TABLET).is_empty());
    devices.settle();
    let phone = devices.members(&[PHONE]);
    assert_eq!(devices.linked(PHONE), phone);
}

#[test]
fn an_account_and_linked_devices_never_mix() {
    let mut devices = Devices::of(&["alice"]);
    let phone = devices.open_alone("Alice");
    let tablet = devices.open_alone("Alice");
    devices.read_linked();
    let offer = devices.at(phone).offer_link().unwrap();
    assert!(devices.at(0).scan_link(&offer.text).is_err());
    assert!(devices.at(0).offer_link().is_err());

    devices.link(phone, tablet);
    super::devices::pin(devices.at(tablet));
    assert!(devices.at(tablet).set_account("alice").is_err());
    let card = devices.at(phone).card().unwrap();
    let first = devices.id(phone);
    assert!(crate::client::Attestation::new(&card, "linked-devices.pigeon", &first).is_err());
}

#[test]
fn a_new_name_or_relay_reaches_the_other_devices() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    devices.at(TABLET).set_name("Alice's tablet").unwrap();
    devices
        .at(TABLET)
        .set_relays(vec!["wss://new.relay.example/ws".into()])
        .unwrap();
    devices.settle();
    let names: Vec<_> = devices.at(PHONE).linked_devices().unwrap();
    assert_eq!(names[1].name, "Alice's tablet");
    let tablet = devices.id(TABLET);
    let bob = devices.at(BOB);
    let contact = bob.directory.contact(&tablet).unwrap();
    assert_eq!(contact.relays, ["wss://new.relay.example/ws"]);
}

#[test]
fn a_device_with_contacts_of_its_own_brings_them_along() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    let carol = devices.open_alone("Carol");
    devices.befriend(LAPTOP, carol);
    devices.link(PHONE, LAPTOP);
    for index in [PHONE, TABLET, LAPTOP] {
        for name in ["bob", "carol"] {
            assert!(devices.at(index).resolve(name).is_ok(), "{index} {name}");
        }
    }
}

#[test]
fn a_new_device_hears_of_every_contact_and_block() {
    let mut devices = world();
    for index in 0..40 {
        let member = MemberId::from_bytes(&[index + 1; 48]).unwrap();
        let id = hex::encode(member.as_bytes());
        devices.at(PHONE).block_member(&id, "Mallory").unwrap();
    }
    devices.link(PHONE, TABLET);
    assert_eq!(devices.at(TABLET).blocked().len(), 40);
    assert_eq!(devices.at(TABLET).contacts().len(), 1);
    let bob = devices.at(TABLET).resolve("bob").unwrap();
    devices.at(PHONE).block(&bob).unwrap();
    devices.settle();
    assert_eq!(devices.at(TABLET).blocked().len(), 41);
}
