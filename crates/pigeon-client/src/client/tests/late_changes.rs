// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The time limits on a contact's changes, from the relay to the history of two
//! devices of one person.

use super::devices::*;
use super::*;
use crate::history::tests::{MemoryKeys, MemoryStore, record_earlier};
use crate::history::{Conversation, HistoryBody, HistoryOption, MessageRef};

const ALICE: usize = 0;
const PHONE: usize = 1;
const TABLET: usize = 2;
const OLD: &str = "0b7c5d1e-0000-4000-8000-000000000001";
const MONTH_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Alice sends Bob what her app never would, and history keeps none of it on
/// her side.
fn send_raw(devices: &mut Devices, command: &str, id: &str, body: proto::direct_application::Body) {
    let alice = devices.at(ALICE);
    let command_body = proto::client_command::Body::SendToPerson(proto::SendToPerson {
        to: Some(proto::send_to_person::To::PersonId(
            person("bob").to_bytes().to_vec(),
        )),
        application: Some(proto::DirectApplication {
            application_id: id.into(),
            body: Some(body),
        }),
        ..Default::default()
    });
    alice.execute_proto(command.into(), command_body).unwrap();
    devices.settle();
}

fn text(text: &str) -> proto::direct_application::Body {
    proto::direct_application::Body::Message(proto::DirectMessage {
        text: text.into(),
        ..Default::default()
    })
}

fn keep(client: &mut Client, keys: &MemoryKeys, store: &MemoryStore) {
    client
        .use_history(HistoryOption::Store {
            keys: std::sync::Arc::new(keys.clone()),
            store: std::sync::Arc::new(store.clone()),
        })
        .unwrap();
}

fn shown(devices: &mut Devices, device: usize) -> Vec<String> {
    let chat = Conversation::Direct(person("alice"));
    let history = devices.at(device).history().unwrap();
    let messages = history.messages(&chat, None, 10).unwrap();
    messages
        .into_iter()
        .map(|message| match message.body {
            HistoryBody::Text { text, .. } => text,
            _ => "deleted".into(),
        })
        .collect()
}

#[test]
fn an_old_message_sent_again_to_a_new_device_can_be_changed_on_neither() {
    let changes = [
        proto::direct_application::Body::Edit(proto::DirectEdit {
            message_id: OLD.into(),
            text: "edited".into(),
        }),
        proto::direct_application::Body::Deletion(proto::DirectDeletion {
            message_id: OLD.into(),
        }),
    ];
    for change in changes {
        let mut devices = Devices::of(&["alice", "bob"]);
        let (keys, store) = (MemoryKeys::default(), MemoryStore::default());
        keep(devices.at(PHONE), &keys, &store);
        devices.at(ALICE).add_person(&person("bob")).unwrap();
        devices.at(PHONE).add_person(&person("alice")).unwrap();
        devices.settle();
        send_raw(&mut devices, "first", OLD, text("old"));
        let sender = devices.at(ALICE).member_id();
        let phone = devices.at(PHONE);
        let message = MessageRef::direct(sender, OLD);
        record_earlier(phone.history_mut().unwrap(), &message, MONTH_MS);
        sync_history(phone).unwrap();

        devices.join("bob");
        let others = keys.on_another_device();
        others.arrive();
        keep(devices.at(TABLET), &others, &store);
        let alices = devices.list("alice", 1, |_| 1);
        devices.at(TABLET).apply_device_list(&alices).unwrap();
        let list = devices.list("bob", 2, |index| if index == TABLET { 2 } else { 1 });
        devices.publish(&list);
        devices.at(TABLET).add_person(&person("alice")).unwrap();
        devices.settle();

        send_raw(&mut devices, "again", OLD, text("old"));
        assert_eq!(shown(&mut devices, TABLET), ["old"], "its core takes it");
        send_raw(&mut devices, "change", &new_uuid(), change);
        assert_eq!(shown(&mut devices, PHONE), ["old"], "too late here");
        assert_ne!(shown(&mut devices, TABLET), ["old"], "its core allows it");

        for _ in 0..3 {
            sync_history(devices.at(TABLET)).unwrap();
            sync_history(devices.at(PHONE)).unwrap();
        }
        assert_eq!(shown(&mut devices, PHONE), ["old"]);
        assert_eq!(shown(&mut devices, TABLET), ["old"]);
    }
}
