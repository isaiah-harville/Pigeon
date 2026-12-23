// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History the client keeps: every message once, whatever step a crash stops,
//! and nothing at all unless the host asks.

use pigeon_core::PersonId;

use super::coordinator::{create_group, trio};
use super::host_keys::{paired_with_host, DeviceKeys};
use super::*;
use crate::directory::TrustLevel;
use crate::history::tests::{MemoryKeys, MemoryStore};
use crate::history::{
    Conversation, HistoryBody, HistoryMessage, HistoryOption, HistoryOrigin, MessageRef,
};
use crate::vault::HISTORY_DATABASE;

pub(super) fn with_history(client: &mut Client) {
    client.use_history(HistoryOption::Local).unwrap();
}

pub(super) fn chat(client: &Client, with: &Client) -> Vec<HistoryMessage> {
    let conversation = Conversation::Direct(PersonId::Device(with.member_id()));
    let history = client.history().unwrap();
    history.messages(&conversation, None, 100).unwrap()
}

fn text(message: &HistoryMessage) -> String {
    match &message.body {
        HistoryBody::Text { text, .. } => text.clone(),
        body => format!("{:?}", std::mem::discriminant(body)),
    }
}

pub(super) fn texts(client: &Client, with: &Client) -> Vec<(bool, String)> {
    chat(client, with)
        .iter()
        .map(|message| (message.mine, text(message)))
        .collect()
}

pub(super) fn recorded(mine: bool, text: &str) -> (bool, String) {
    (mine, text.to_owned())
}

pub(super) struct Pair {
    pub(super) alice: Client,
    pub(super) bob: Client,
    pub(super) a: tempfile::TempDir,
    pub(super) b: tempfile::TempDir,
}

pub(super) fn pair() -> Pair {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a.path(), b.path());
    with_history(&mut alice);
    with_history(&mut bob);
    Pair { alice, bob, a, b }
}

#[test]
fn a_host_that_does_not_ask_gets_no_history_and_no_file() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a.path(), b.path());
    send_unread(&mut alice, &mut bob, "hello");
    bob.use_history(HistoryOption::default()).unwrap();
    assert_eq!(drain(&mut bob).iter().filter_map(message).count(), 1);
    assert!(bob.history().is_none());
    assert!(sync_history(&mut bob).is_err());
    assert!(!b.path().join(HISTORY_DATABASE).exists());
}

#[test]
fn a_received_message_is_recorded_once_wherever_a_crash_comes() {
    for crash_after in ["receive", "next_event", "record", "ack"] {
        let mut pair = pair();
        let id = send_unread(&mut pair.alice, &mut pair.bob, "hello");
        if crash_after != "receive" {
            let event = pair.bob.next_event().unwrap().expect("the message");
            assert_eq!(
                texts(&pair.bob, &pair.alice),
                [recorded(false, "hello")],
                "in history before the host has the event"
            );
            if crash_after == "ack" {
                pair.bob.ack(&event.id).unwrap();
            }
        }
        drop(pair.bob);
        let mut bob = reopen(pair.b.path());
        with_history(&mut bob);
        let events = drain(&mut bob);
        let handed_over = events.iter().filter_map(message).count();
        assert_eq!(handed_over, usize::from(crash_after != "ack"));
        let messages = chat(&bob, &pair.alice);
        assert_eq!(messages.len(), 1, "crash after {crash_after}");
        assert_eq!(messages[0].message.id(), id);
        assert_eq!(messages[0].origin, HistoryOrigin::ThisDevice);
        assert!(messages[0].sent_at_ms > 0);
    }
}

#[test]
fn a_sent_message_is_recorded_and_sent_once_wherever_a_crash_comes() {
    for core_ran in [false, true] {
        let mut pair = pair();
        let to_bob = pair.alice.resolve("Bob").unwrap();
        let body =
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: to_bob.member().unwrap().as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: new_uuid(),
                    body: Some(proto::direct_application::Body::Message(
                        proto::DirectMessage {
                            text: "hello".into(),
                            sender_timestamp_ms: 1,
                            ..Default::default()
                        },
                    )),
                }),
                sender_contact_card: Vec::new(),
            });
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id: "send-1".into(),
            body: Some(body.clone()),
        };
        let history = pair.alice.history().unwrap();
        history.begin_send(&command.encode_to_vec()).unwrap();
        if core_ran {
            pair.alice.execute_proto("send-1".into(), body).unwrap();
        }
        drop(pair.alice);

        let mut alice = reopen(pair.a.path());
        with_history(&mut alice);
        assert_eq!(texts(&alice, &pair.bob), [recorded(true, "hello")]);
        assert_eq!(alice.pending_deposits().unwrap().len(), 1);
        with_history(&mut alice);
        assert_eq!(alice.pending_deposits().unwrap().len(), 1);
        let received = deliver(&mut alice, &mut pair.bob);
        assert_eq!(received.iter().filter_map(message).count(), 1);
    }
}

#[test]
fn a_repeated_send_and_a_repeated_event_change_nothing() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    let id = new_uuid();
    for text in ["first", "second"] {
        let id = id.to_ascii_lowercase();
        pair.alice
            .send_message(&to_bob, &text.into(), None, Some(&id))
            .unwrap();
    }
    pair.alice
        .send_message(&to_bob, &"third".into(), None, Some(&id))
        .unwrap();
    assert_eq!(texts(&pair.alice, &pair.bob), [recorded(true, "first")]);
    let reference = MessageRef::direct(pair.alice.member_id(), &id);
    let history = pair.alice.history_mut().unwrap();
    history.delete_for_me(&reference).unwrap();
    pair.alice
        .send_message(&to_bob, &"fourth".into(), None, Some(&id))
        .unwrap();
    assert!(texts(&pair.alice, &pair.bob).is_empty());
}

#[test]
fn a_refused_send_is_not_in_history() {
    let mut pair = pair();
    let c = tempfile::tempdir().unwrap();
    let carol = client(c.path(), "Carol", "wss://c.relay.example/ws");
    let card = card::share_link(&carol.card().unwrap());
    let to_carol = pair.alice.add_contact(&card, false).unwrap();
    pair.alice.send_text(&to_carol, "introduction").unwrap();
    assert!(pair.alice.send_text(&to_carol, "too soon").is_err());
    assert_eq!(texts(&pair.alice, &carol), [recorded(true, "introduction")]);
    let history = pair.alice.history().unwrap();
    assert!(history.unfinished_sends().unwrap().is_empty());
}

#[test]
fn edits_and_deletes_change_both_histories_and_follow_the_rules() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    let to_alice = pair.bob.resolve("Alice").unwrap();
    let first = pair.alice.send_text(&to_bob, "helo").unwrap();
    let second = pair.alice.send_text(&to_bob, "oops").unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    pair.alice
        .edit_text(&to_bob, &first, "hello", None)
        .unwrap();
    pair.alice.delete_for_everyone(&to_bob, &second).unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    for (client, other) in [(&pair.alice, &pair.bob), (&pair.bob, &pair.alice)] {
        let messages = chat(client, other);
        assert_eq!(text(&messages[0]), "hello");
        assert!(messages[1].body == HistoryBody::Deleted);
    }
    for refused in [
        pair.bob.edit_text(&to_alice, &first, "forged", None),
        pair.bob.delete_for_everyone(&to_alice, &first),
        pair.alice.edit_text(&to_bob, &first, "", None),
    ] {
        assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    }
    assert!(pair.bob.pending_deposits().unwrap().is_empty());
}

#[test]
fn an_ephemeral_chat_is_recorded_by_neither_side() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    let to_alice = pair.bob.resolve("Alice").unwrap();
    pair.alice.set_ephemeral(&to_bob, true).unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    pair.alice.send_text(&to_bob, "vanishes").unwrap();
    let seen = settle(&mut pair.alice, &mut pair.bob);
    assert_eq!(seen.iter().filter_map(message).count(), 1);
    pair.bob.send_text(&to_alice, "also vanishes").unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    assert!(texts(&pair.alice, &pair.bob).is_empty());
    assert!(texts(&pair.bob, &pair.alice).is_empty());
    pair.bob.set_ephemeral(&to_alice, false).unwrap();
    pair.bob.send_text(&to_alice, "recorded").unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    assert_eq!(texts(&pair.alice, &pair.bob), [recorded(false, "recorded")]);
}

#[test]
fn group_messages_edits_and_deletes_are_one_fact_on_every_device() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = pigeon_core::SigningKeypair::from_seed(&[0x61; 32]);
    let (group, coordination) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let id = hex::encode(group);
    let (keys, store) = (MemoryKeys::default(), MemoryStore::default());
    // One person, for this test: both sides write to one store.
    alice
        .use_history(HistoryOption::Store {
            keys: std::sync::Arc::new(keys.clone()),
            store: std::sync::Arc::new(store.clone()),
        })
        .unwrap();
    bob.use_history(HistoryOption::Store {
        keys: std::sync::Arc::new(keys.clone()),
        store: std::sync::Arc::new(store.clone()),
    })
    .unwrap();
    drain(&mut alice);
    drain(&mut bob);
    let mut sequence = 100;
    let mut carry = |alice: &mut Client, bob: &mut Client| {
        for item in alice.snapshot().unwrap().pending_outbound {
            if item.kind == proto::OutboundKind::GroupMessage as i32 {
                sequence += 1;
                bob.apply_group_entry(&coordination, false, sequence, item.payload);
                alice.group_item_delivered(&item.item_id).unwrap();
            }
        }
        drain(alice);
        drain(bob);
    };
    let first = alice.send_group_text(&id, "helo").unwrap();
    let second = alice.send_group_text(&id, "oops").unwrap();
    carry(&mut alice, &mut bob);
    alice.edit_group_text(&id, &first, "hello", None).unwrap();
    alice
        .delete_group_message_for_everyone(&id, &second)
        .unwrap();
    alice.send_group_reaction(&id, &first, Some("+1")).unwrap();
    carry(&mut alice, &mut bob);

    let shown = |client: &Client| {
        let chat = Conversation::Group(group);
        let history = client.history().unwrap();
        history.messages(&chat, None, 10).unwrap()
    };
    for _ in 0..2 {
        sync_history(&mut alice).unwrap();
        sync_history(&mut bob).unwrap();
    }
    for client in [&alice, &bob] {
        let messages = shown(client);
        assert_eq!(messages.len(), 2);
        let HistoryBody::Text { text, earlier, .. } = &messages[0].body else {
            panic!("not a text");
        };
        assert_eq!((text.as_str(), earlier.len()), ("hello", 1));
        let reactions = &messages[0].reactions;
        assert_eq!(reactions.len(), 1);
        assert_eq!(reactions[0].from, alice.member_id());
        assert!(messages[1].body == HistoryBody::Deleted);
        let name = client.history().unwrap().group_name(&group).unwrap();
        assert_eq!(name, Some(client.group(&id).unwrap().name));
    }
    assert!(matches!(
        bob.edit_group_text(&id, &first, "forged", None),
        Err(ClientError::NotAllowed(_))
    ));
}

#[test]
fn contacts_are_written_without_verified_in_person() {
    let mut pair = pair();
    let option = HistoryOption::Store {
        keys: std::sync::Arc::new(MemoryKeys::default()),
        store: std::sync::Arc::new(MemoryStore::default()),
    };
    pair.alice.use_history(option).unwrap();
    let bob = pair.alice.resolve("Bob").unwrap();
    assert_eq!(bob.trust, TrustLevel::VerifiedInPerson);
    sync_history(&mut pair.alice).unwrap();
    let contacts = pair.alice.history().unwrap().contacts().unwrap();
    assert_eq!(contacts.len(), 1);
    assert_eq!(contacts[0].name, "Bob");
    assert_eq!(contacts[0].vouched, None);
    let card = card::verify(&contacts[0].card).unwrap();
    assert_eq!(card.member_id, pair.bob.member_id());
    assert_eq!(card.encoded, pair.bob.card().unwrap());

    pair.alice.block(&bob).unwrap();
    sync_history(&mut pair.alice).unwrap();
    assert!(pair.alice.history().unwrap().contacts().unwrap()[0].blocked);
}

#[test]
fn reading_is_recorded_with_the_receipt() {
    let mut pair = pair();
    let id = send_unread(&mut pair.alice, &mut pair.bob, "hello");
    drain(&mut pair.bob);
    let to_alice = pair.bob.resolve("Alice").unwrap();
    pair.bob.mark_read(&to_alice, &[id]).unwrap();
    let conversation = Conversation::Direct(PersonId::Device(pair.alice.member_id()));
    let read = pair.bob.history().unwrap().read_up_to_ms(&conversation);
    let recorded_at = chat(&pair.bob, &pair.alice)[0].recorded_at_ms;
    assert_eq!(read.unwrap(), Some(recorded_at));
}

#[test]
fn a_locked_device_records_what_arrives_and_sends_nothing_it_was_refused() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let keys = DeviceKeys::new(7);
    let (mut ada, mut bob, to_bob) = paired_with_host(a.path(), b.path(), &keys);
    with_history(&mut ada);
    keys.lock(true);
    send_unread(&mut bob, &mut ada, "while locked");
    ada.next_event().unwrap().expect("the message");
    assert_eq!(texts(&ada, &bob), [recorded(false, "while locked")]);
    assert!(ada.send_text(&to_bob, "refused").unwrap_err().needs_keys());
    keys.lock(false);
    ada.keys_available().unwrap();
    assert_eq!(texts(&ada, &bob), [recorded(false, "while locked")]);
    assert!(ada.pending_deposits().unwrap().is_empty());
}

#[test]
fn erasing_a_vault_erases_its_history() {
    let mut pair = pair();
    send_unread(&mut pair.alice, &mut pair.bob, "hello");
    drain(&mut pair.bob);
    drop(pair.bob);
    assert!(pair.b.path().join(HISTORY_DATABASE).exists());
    Vault::erase(pair.b.path()).unwrap();
    let left = std::fs::read_dir(pair.b.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "vault.lock");
    assert_eq!(left.count(), 0);
}
