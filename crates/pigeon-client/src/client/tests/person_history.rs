// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One history for a person, whichever device wrote.

use super::devices::*;
use super::group_world::GroupWorld;
use super::history::with_history;
use super::*;
use crate::history::{Conversation, HistoryBody, HistoryMessage};

const PHONE: usize = 0;
const LAPTOP: usize = 1;
const BOB: usize = 2;
const TABLET: usize = 3;

fn chat(devices: &mut Devices, device: usize, with: &str) -> Vec<HistoryMessage> {
    let history = devices.at(device).history().unwrap();
    let conversation = Conversation::Direct(person(with));
    assert_eq!(history.conversations().unwrap(), [conversation]);
    history.messages(&conversation, None, 100).unwrap()
}

fn texts(messages: &[HistoryMessage]) -> Vec<(bool, &str)> {
    messages
        .iter()
        .map(|message| match &message.body {
            HistoryBody::Text { text, .. } => (message.mine, text.as_str()),
            _ => (message.mine, "deleted"),
        })
        .collect()
}

#[test]
fn a_chat_from_before_accounts_goes_on_as_the_chat_with_the_person() {
    let mut devices = Devices::unsigned(&["alice", "alice", "bob", "bob"]);
    for device in 0..4 {
        with_history(devices.at(device));
    }
    let bob_card = card::qr_payload(&devices.at(BOB).card().unwrap());
    let alice_card = card::qr_payload(&devices.at(PHONE).card().unwrap());
    let bob = devices.at(PHONE).add_contact(&bob_card, true).unwrap();
    let alice = devices.at(BOB).add_contact(&alice_card, true).unwrap();
    devices.at(PHONE).send_text(&bob, "before").unwrap();
    devices.at(BOB).send_text(&alice, "before too").unwrap();
    devices.settle();

    devices.sign_in();
    devices.at(PHONE).send_text(&bob, "after").unwrap();
    devices.settle();
    devices.at(BOB).send_text(&alice, "to all").unwrap();
    devices.settle();
    devices
        .at(TABLET)
        .send_text(&person("alice"), "from the tablet")
        .unwrap();
    devices.settle();

    let expected = [
        (true, "before"),
        (false, "before too"),
        (true, "after"),
        (false, "to all"),
        (false, "from the tablet"),
    ];
    assert_eq!(texts(&chat(&mut devices, PHONE, "bob")), expected);
    assert_eq!(texts(&chat(&mut devices, LAPTOP, "bob")), expected[2..]);
}

#[test]
fn a_message_sent_on_one_device_is_edited_and_deleted_on_another() {
    let mut devices = Devices::of(&["alice", "alice", "bob"]);
    for device in 0..3 {
        with_history(devices.at(device));
    }
    devices.at(PHONE).add_person(&person("bob")).unwrap();
    devices.at(BOB).add_person(&person("alice")).unwrap();
    devices.settle();
    let first = devices.at(PHONE).send_text(&person("bob"), "tpyo").unwrap();
    let second = devices.at(PHONE).send_text(&person("bob"), "oops").unwrap();
    devices.settle();
    let laptop = devices.at(LAPTOP);
    laptop
        .edit_text(&person("bob"), &first, "typo", None)
        .unwrap();
    laptop.delete_for_everyone(&person("bob"), &second).unwrap();
    devices.settle();
    for (device, with, mine) in [
        (PHONE, "bob", true),
        (LAPTOP, "bob", true),
        (BOB, "alice", false),
    ] {
        let messages = chat(&mut devices, device, with);
        assert_eq!(
            texts(&messages),
            [(mine, "typo"), (mine, "deleted")],
            "{device}"
        );
    }
    let refused = devices
        .at(BOB)
        .edit_text(&person("alice"), &first, "forged", None);
    assert!(refused.is_err());
}

#[test]
fn a_group_message_is_changed_from_another_device_in_everyones_history() {
    let mut world = GroupWorld::of(&["alice", "alice", "bob"]);
    for device in 0..3 {
        with_history(world.devices.at(device));
    }
    let group = world.found(PHONE, &[2]);
    let id = Conversation::Group(hex::decode(&group).unwrap().try_into().unwrap());
    let phone = world.devices.at(PHONE);
    let first = phone.send_group_text(&group, "first").unwrap();
    let second = phone.send_group_text(&group, "second").unwrap();
    world.settle();
    let laptop = world.devices.at(LAPTOP);
    laptop
        .edit_group_text(&group, &first, "edited", None)
        .unwrap();
    laptop
        .delete_group_message_for_everyone(&group, &second)
        .unwrap();
    let bob = world.devices.at(2);
    assert!(matches!(
        bob.edit_group_text(&group, &first, "not mine", None),
        Err(ClientError::NotAllowed(_))
    ));
    world.settle();
    for (device, mine) in [(PHONE, true), (LAPTOP, true), (2, false)] {
        let history = world.devices.at(device).history().unwrap();
        let messages = history.messages(&id, None, 10).unwrap();
        assert_eq!(texts(&messages), [(mine, "edited"), (mine, "deleted")]);
    }
}
