// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a user decides about someone on one device, on all of their devices.

use super::devices::*;
use super::*;
use crate::event::{OwnAction, PersonEvent};

const PHONE: usize = 0;
const LAPTOP: usize = 1;
const BOB: usize = 2;
const TABLET: usize = 3;

fn bob_wrote_first() -> Devices {
    let mut devices = Devices::of(&["alice", "alice", "bob", "bob"]);
    devices.at(BOB).add_person(&person("alice")).unwrap();
    devices.at(BOB).send_text(&person("alice"), "hi").unwrap();
    devices.settle();
    devices
}

fn acquainted() -> Devices {
    let mut devices = Devices::of(&["alice", "alice", "bob", "bob"]);
    devices.at(PHONE).add_person(&person("bob")).unwrap();
    devices.at(BOB).add_person(&person("alice")).unwrap();
    devices.settle();
    for (device, to) in [(PHONE, "bob"), (BOB, "alice"), (TABLET, "alice")] {
        devices.at(device).send_text(&person(to), "hello").unwrap();
        devices.settle();
    }
    devices.forget_events();
    devices
}

fn decisions(events: &[EventBody]) -> Vec<OwnAction> {
    events
        .iter()
        .filter_map(|event| match event {
            EventBody::Person(PersonEvent::OwnDevice { action, .. }) => Some(action.clone()),
            _ => None,
        })
        .collect()
}

fn received(events: &[EventBody]) -> usize {
    events.iter().filter_map(message).count()
}

#[test]
fn a_request_accepted_on_one_device_is_accepted_on_the_other() {
    let mut devices = bob_wrote_first();
    for device in [PHONE, LAPTOP] {
        assert!(
            devices
                .events(device)
                .iter()
                .any(|event| matches!(event, EventBody::Message { request: true, .. }))
        );
        assert_eq!(devices.at(device).requests().count(), 1);
    }
    let request = devices.at(PHONE).requests().next().unwrap().clone();
    devices.at(PHONE).accept_request(&request).unwrap();
    devices.settle();
    assert!(matches!(
        decisions(&devices.events(LAPTOP))[..],
        [OwnAction::Accepted { .. }]
    ));
    assert_eq!(devices.at(LAPTOP).requests().count(), 0);

    devices
        .at(LAPTOP)
        .send_text(&person("bob"), "hi Bob")
        .unwrap();
    devices.settle();
    assert_eq!(received(&devices.events(BOB)), 1);
    assert_eq!(received(&devices.events(TABLET)), 1);
}

#[test]
fn a_request_declined_on_one_device_is_gone_from_the_other() {
    let mut devices = bob_wrote_first();
    let request = devices.at(PHONE).requests().next().unwrap().clone();
    devices.at(PHONE).decline_request(&request).unwrap();
    devices.settle();
    assert_eq!(decisions(&devices.events(LAPTOP)), [OwnAction::Declined]);
    for device in [PHONE, LAPTOP] {
        assert!(devices.at(device).contacts().is_empty());
    }
}

#[test]
fn a_block_covers_every_device_of_the_person_on_every_device_of_the_user() {
    let mut devices = acquainted();
    devices
        .at(PHONE)
        .block_person(&person("bob"), "Bob")
        .unwrap();
    devices.settle();
    assert_eq!(
        decisions(&devices.events(LAPTOP)),
        [OwnAction::Blocked { name: "Bob".into() }]
    );
    devices.forget_events();

    let watch = devices.join("bob");
    let list = devices.list("bob", 2, |index| if index == watch { 2 } else { 1 });
    devices.publish(&list);
    let alice = devices.list("alice", 1, |_| 1);
    devices.at(watch).apply_device_list(&alice).unwrap();
    devices.at(watch).add_person(&person("alice")).unwrap();
    for device in [BOB, TABLET, watch] {
        devices
            .at(device)
            .send_text(&person("alice"), "hello?")
            .unwrap();
    }
    devices.settle();
    for device in [PHONE, LAPTOP] {
        assert_eq!(received(&devices.events(device)), 0);
        assert!(devices.at(device).contacts().is_empty());
        assert_eq!(devices.at(device).blocked().len(), 1);
        assert!(devices.at(device).send_text(&person("bob"), "no").is_err());
    }

    let blocked = devices.at(LAPTOP).blocked()[0].clone();
    devices.at(LAPTOP).unblock(&blocked).unwrap();
    devices.settle();
    assert_eq!(decisions(&devices.events(PHONE)), [OwnAction::Unblocked]);
    for device in [PHONE, LAPTOP] {
        assert!(devices.at(device).blocked().is_empty());
        assert!(devices.at(device).contacts().is_empty(), "a request again");
    }
}

#[test]
fn a_removed_person_is_removed_with_every_device_on_this_device_only() {
    let mut devices = acquainted();
    assert_eq!(devices.at(PHONE).contacts().len(), 2);
    devices.at(PHONE).remove_person(&person("bob")).unwrap();
    devices.settle();
    assert!(devices.at(PHONE).contacts().is_empty());
    assert!(devices.at(PHONE).send_text(&person("bob"), "gone").is_err());
    assert_eq!(devices.at(LAPTOP).contacts().len(), 2);
}

#[test]
fn a_person_added_before_the_other_device_has_their_list_is_added_with_it() {
    let mut devices = Devices::of(&["alice", "alice"]);
    let bob = devices.join("bob");
    let list = devices.list("bob", 1, |_| 1);
    devices.at(PHONE).apply_device_list(&list).unwrap();
    devices.at(PHONE).add_person(&person("bob")).unwrap();
    devices.settle();
    let wanted = EventBody::Person(PersonEvent::DeviceListWanted {
        account: (&account("bob")).into(),
    });
    assert!(devices.events(LAPTOP).contains(&wanted));
    assert!(
        devices
            .at(LAPTOP)
            .send_text(&person("bob"), "early")
            .is_err()
    );

    devices.reopen(LAPTOP);
    devices.at(LAPTOP).apply_device_list(&list).unwrap();
    let alice = devices.list("alice", 1, |_| 1);
    devices.at(bob).apply_device_list(&alice).unwrap();
    devices
        .at(LAPTOP)
        .send_text(&person("bob"), "hello")
        .unwrap();
    devices.settle();
    assert_eq!(received(&devices.events(bob)), 1);
}

#[test]
fn a_decision_read_twice_does_not_undo_a_later_one_made_here() {
    let mut devices = acquainted();
    devices
        .at(PHONE)
        .block_person(&person("bob"), "Bob")
        .unwrap();
    let laptop = devices.at(LAPTOP).mailbox_address();
    for deposit in devices.at(PHONE).pending_deposits().unwrap() {
        if deposit.recipient == laptop {
            devices.at(LAPTOP).receive(&decode(&deposit));
        }
    }
    let laptop = devices.at(LAPTOP);
    let event = laptop.next_event().unwrap().unwrap();
    assert_eq!(decisions(std::slice::from_ref(&event.body)).len(), 1);
    let blocked = laptop.blocked()[0].clone();
    laptop.unblock(&blocked).unwrap();
    assert_eq!(laptop.next_event().unwrap().unwrap().id, event.id);
    assert!(laptop.blocked().is_empty());
}

#[test]
fn a_list_is_asked_for_once_a_day_and_not_while_it_is_fresh() {
    let mut devices = acquainted();
    let bob = person("bob");
    let phone = devices.at(PHONE);
    assert!(phone.lists_to_refresh(&bob).unwrap().is_empty());
    phone.send_text(&bob, "fresh").unwrap();
    assert!(phone.next_wanted_list().is_none());

    phone.want_list(&account("bob"));
    phone.want_list(&account("bob"));
    let wanted = phone.next_wanted_list().unwrap();
    assert!(phone.forget_wanted_list(&wanted.id));
    phone.want_list(&account("bob"));
    assert!(phone.next_wanted_list().is_none());
}

#[test]
fn a_directory_written_before_people_had_accounts_still_opens() {
    let member = "ab".repeat(48);
    let old = serde_json::json!({
        "name": "Me",
        "relays": ["wss://relay.example/ws"],
        "contacts": [{
            "member_id": member,
            "name": "Bob",
            "relays": [],
            "relationship": "Contact",
            "trust": "Unverified"
        }],
        "blocked": [{ "member_id": "cd".repeat(48), "name": "Eve" }]
    });
    let directory: crate::directory::Directory = serde_json::from_value(old).unwrap();
    let contact = &directory.contacts[0];
    assert_eq!(contact.conversation_id(), member);
    assert!(contact.account.is_none());
    assert!(directory.blocked[0].account.is_none());
}
