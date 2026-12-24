// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History the client keeps, when a user links a device in an app that has no
//! accounts.

use std::collections::HashMap;

use pigeon_core::PersonId;

use super::approval::{BOB, Home, PHONE, TABLET};
use super::devices::Devices;
use super::history::{recorded, with_history};
use crate::attachment::tests::{Relay, Relays};
use crate::history::{
    Conversation, HistoryBody, HistoryImport, HistoryMessage, ImportedMessage, MessageRef,
};

fn texts(messages: &[HistoryMessage]) -> Vec<(bool, String)> {
    messages
        .iter()
        .map(|message| match &message.body {
            HistoryBody::Text { text, .. } => (message.mine, text.clone()),
            _ => (message.mine, "-".into()),
        })
        .collect()
}

/// The only chat that `on` has, read under the name that history gives it.
fn only_chat(devices: &mut Devices, on: usize) -> (Conversation, Vec<(bool, String)>) {
    let history = devices.at(on).history().unwrap();
    let [chat] = history.conversations().unwrap()[..] else {
        panic!("one chat for one person");
    };
    let messages = history.messages(&chat, None, 100).unwrap();
    (chat, texts(&messages))
}

fn say(devices: &mut Devices, from: usize, to: &str, text: &str) {
    let to = devices.at(from).resolve(to).unwrap();
    devices.at(from).send_text(&to, text).unwrap();
    devices.settle();
}

fn world() -> Devices {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
    devices.read_linked();
    for device in [PHONE, BOB, TABLET] {
        with_history(devices.at(device));
    }
    devices.befriend(PHONE, BOB);
    devices
}

#[test]
fn a_chat_from_before_linking_goes_on_as_one_chat_with_the_person() {
    let mut devices = world();
    let phone = Conversation::Direct(PersonId::Device(devices.member(PHONE)));
    let from_app = ImportedMessage {
        message: MessageRef::direct(devices.member(PHONE), "app-1"),
        conversation: phone,
        mine: false,
        recorded_at_ms: 1,
        sent_at_ms: 1,
        body: HistoryBody::Text {
            text: "from the app's own store".into(),
            earlier: Vec::new(),
            reply: None,
            link_preview: None,
            preview_image: None,
            attachments: Vec::new(),
        },
        reactions: Vec::new(),
    };
    let import = HistoryImport {
        messages: vec![from_app],
        ..HistoryImport::default()
    };
    let bob = devices.at(BOB).history_mut().unwrap();
    bob.import_messages(&import, 2).unwrap();
    say(&mut devices, PHONE, "bob", "before");
    assert_eq!(only_chat(&mut devices, BOB).0, phone);

    devices.link(PHONE, TABLET);
    say(&mut devices, TABLET, "bob", "from the tablet");
    say(&mut devices, BOB, "alice", "to both");
    let tablet = devices.member(TABLET);
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    devices.settle();
    say(&mut devices, PHONE, "bob", "after");

    let expected = [
        recorded(false, "from the app's own store"),
        recorded(false, "before"),
        recorded(false, "from the tablet"),
        recorded(true, "to both"),
        recorded(false, "after"),
    ];
    let (chat, messages) = only_chat(&mut devices, BOB);
    assert!(matches!(chat, Conversation::Direct(PersonId::Account(_))));
    assert_eq!(messages, expected);
    let history = devices.at(BOB).history().unwrap();
    let by_device = history.messages(&phone, None, 100).unwrap();
    assert_eq!(texts(&by_device), expected);
}

#[test]
fn a_linked_device_gets_old_messages_once_the_user_approves_it() {
    let mut devices = world();
    say(&mut devices, BOB, "alice", "old");
    say(&mut devices, PHONE, "bob", "old too");
    devices.link(PHONE, TABLET);
    let mut home = Home {
        devices,
        relays: Relays::default().with("wss://relay.example/ws", Relay::default()),
        added: HashMap::new(),
        version: 1,
    };
    let tablet = home.devices.at(TABLET);
    assert!(
        tablet
            .history()
            .unwrap()
            .conversations()
            .unwrap()
            .is_empty()
    );
    tablet
        .ask_for_old_messages("Sam's tablet", "Tablet")
        .unwrap();
    home.devices.settle();
    home.sync();
    let history = home.devices.at(TABLET).history().unwrap();
    assert!(history.conversations().unwrap().is_empty());

    home.approve(PHONE, TABLET);
    home.sync();
    let (_, messages) = only_chat(&mut home.devices, TABLET);
    assert_eq!(
        messages,
        [recorded(false, "old"), recorded(true, "old too")]
    );
}
