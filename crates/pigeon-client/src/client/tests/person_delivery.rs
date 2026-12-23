// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What each device of two people sees of their conversation.

use super::devices::*;
use super::*;
use crate::event::{DeviceChange, OwnAction, PersonEvent};

const PHONE: usize = 0;
const LAPTOP: usize = 1;
const BOB: usize = 2;
const TABLET: usize = 3;

/// Alice has a phone and a laptop, Bob a phone and a tablet. Each added the
/// other on one device.
fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&["alice", "alice", "bob", "bob"]);
    devices.at(PHONE).add_person(&person("bob")).unwrap();
    devices.at(BOB).add_person(&person("alice")).unwrap();
    devices.settle();
    devices.forget_events();
    devices
}

/// The same, after every device has written.
fn acquainted() -> Devices {
    let mut devices = alice_and_bob();
    for (device, to) in [
        (PHONE, "bob"),
        (LAPTOP, "bob"),
        (BOB, "alice"),
        (TABLET, "alice"),
    ] {
        devices.at(device).send_text(&person(to), "hello").unwrap();
        devices.settle();
    }
    devices.forget_events();
    devices
}

fn texts(events: &[EventBody]) -> Vec<(String, String)> {
    events
        .iter()
        .filter_map(|event| match event {
            EventBody::Message { from, text, .. } => {
                Some((from.conversation_id.clone(), text.clone()))
            }
            EventBody::Person(PersonEvent::OwnDevice {
                conversation_id,
                action: OwnAction::Message { text, .. },
                ..
            }) => Some((conversation_id.clone(), format!("me: {text}"))),
            _ => None,
        })
        .collect()
}

fn sent(events: &[EventBody]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            EventBody::Sent { message_id } => Some(message_id.as_str()),
            _ => None,
        })
        .collect()
}

fn own_actions(events: Vec<EventBody>) -> Vec<(String, OwnAction)> {
    events
        .into_iter()
        .filter_map(|event| match event {
            EventBody::Person(PersonEvent::OwnDevice {
                conversation_id,
                action,
                ..
            }) => Some((conversation_id, action)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_message_reaches_every_device_of_both_people_in_one_conversation() {
    let mut devices = alice_and_bob();
    let (with_alice, with_bob) = (conversation("alice"), conversation("bob"));

    let id = devices
        .at(PHONE)
        .send_text(&person("bob"), "hello")
        .unwrap();
    devices.settle();
    for device in [BOB, TABLET] {
        assert_eq!(
            texts(&devices.events(device)),
            [(with_alice.clone(), "hello".into())]
        );
    }
    assert_eq!(
        texts(&devices.events(LAPTOP)),
        [(with_bob.clone(), "me: hello".into())]
    );
    let on_phone = devices.events(PHONE);
    assert_eq!(
        sent(&on_phone).iter().filter(|sent| **sent == id).count(),
        1,
        "one message is sent once, to however many devices"
    );

    let alice = devices.at(TABLET).contacts()[0].clone();
    devices.at(TABLET).send_text(&alice, "hi both").unwrap();
    devices.settle();
    for device in [PHONE, LAPTOP] {
        assert_eq!(
            texts(&devices.events(device)),
            [(with_bob.clone(), "hi both".into())]
        );
    }
    assert_eq!(
        texts(&devices.events(BOB)),
        [(with_alice, "me: hi both".into())]
    );
}

#[test]
fn every_device_that_writes_joins_the_contacts_of_the_person() {
    let mut devices = acquainted();
    let mut names: Vec<_> = [BOB, TABLET].map(|index| devices.id(index)).into();
    names.sort();
    for device in [PHONE, LAPTOP] {
        let client = devices.at(device);
        let mut listed: Vec<_> = client
            .contacts()
            .iter()
            .map(|contact| contact.member_id.clone())
            .collect();
        listed.sort();
        assert_eq!(listed, names);
        for contact in client.contacts() {
            assert_eq!(contact.conversation_id(), conversation("bob"));
            assert_eq!(contact.relationship, Relationship::Contact);
            assert!(matches!(contact.trust, TrustLevel::DirectoryVouched { .. }));
        }
        assert_eq!(
            client.resolve("bob").unwrap().relationship,
            Relationship::Contact
        );
    }
}

#[test]
fn a_person_is_verified_once_every_device_is() {
    let mut devices = acquainted();
    let bob = person("bob");
    let [phone, tablet] = [BOB, TABLET].map(|index| devices.id(index));
    let alice = devices.at(PHONE);
    alice.mark_verified(&phone).unwrap();
    assert!(!alice.is_verified(&bob).unwrap());
    alice.mark_verified(&tablet).unwrap();
    assert!(alice.is_verified(&bob).unwrap());

    devices.join("bob");
    let list = devices.list("bob", 2, |index| if index > TABLET { 2 } else { 1 });
    devices.at(PHONE).apply_device_list(&list).unwrap();
    assert!(!devices.at(PHONE).is_verified(&bob).unwrap());
}

#[test]
fn a_device_added_mid_chat_gets_later_messages_and_a_removed_one_gets_none() {
    let mut devices = acquainted();
    let watch = devices.join("bob");
    let list = devices.list("bob", 2, |index| if index == watch { 2 } else { 1 });
    devices.publish(&list);
    let alice_list = devices.list("alice", 1, |_| 1);
    devices.at(watch).apply_device_list(&alice_list).unwrap();
    devices.at(watch).add_person(&person("alice")).unwrap();
    devices.settle();
    let added = devices.events(PHONE);
    let expected = EventBody::Person(PersonEvent::DevicesChanged {
        account: (&account("bob")).into(),
        conversation_id: conversation("bob"),
        change: DeviceChange {
            added: vec![devices.id(watch)],
            ..DeviceChange::default()
        },
    });
    assert!(added.contains(&expected), "{added:?}");

    devices
        .at(PHONE)
        .send_text(&person("bob"), "to all three")
        .unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(watch)).len(), 1);
    devices
        .at(watch)
        .send_text(&person("alice"), "from the watch")
        .unwrap();
    devices.settle();
    let from_watch = devices.events(PHONE);
    assert!(
        from_watch.contains(&EventBody::Person(PersonEvent::ConversationRenamed {
            from: devices.id(watch),
            to: conversation("bob"),
        }))
    );
    assert_eq!(texts(&from_watch).len(), 1);

    let list = devices.list_of(
        "bob",
        3,
        |index| if index == watch { 2 } else { 1 },
        |index| index != watch,
    );
    devices.publish(&list);
    devices.forget_events();
    devices
        .at(PHONE)
        .send_text(&person("bob"), "to two")
        .unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(BOB)).len(), 1);
    assert!(texts(&devices.events(watch)).is_empty());
    let gone = devices.id(watch);
    assert!(
        devices
            .at(PHONE)
            .contacts()
            .iter()
            .all(|contact| contact.member_id != gone)
    );
}

#[test]
fn a_device_the_user_calls_not_theirs_is_cut_off_by_everyone() {
    let mut devices = acquainted();
    let planted = devices.join("bob");
    let list = devices.list("bob", 2, |index| if index == planted { 2 } else { 1 });
    devices.publish(&list);
    devices.settle();
    devices.forget_events();

    let id = devices.at(planted).member_id();
    devices.at(BOB).reject_device(&id).unwrap();
    devices
        .at(BOB)
        .send_text(&person("alice"), "that was not me")
        .unwrap();
    devices.settle();
    let rejected = |event: &EventBody| {
        matches!(event, EventBody::Person(PersonEvent::DevicesChanged { change, .. })
            if change.rejected == [hex::encode(id.as_bytes())])
    };
    for device in [PHONE, BOB, TABLET] {
        assert!(devices.events(device).iter().any(rejected), "{device}");
    }
    devices
        .at(PHONE)
        .send_text(&person("bob"), "thanks")
        .unwrap();
    devices.settle();
    assert!(texts(&devices.events(planted)).is_empty());
    assert_eq!(texts(&devices.events(TABLET)).len(), 1);
}

#[test]
fn a_device_that_cannot_be_reached_holds_up_nobody() {
    let mut devices = acquainted();
    devices.unreachable.insert(BOB);
    let first = devices.at(PHONE).send_text(&person("bob"), "one").unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(TABLET)).len(), 1);
    assert_eq!(sent(&devices.events(PHONE)), [first]);

    devices.unreachable.clear();
    devices.settle();
    assert_eq!(texts(&devices.events(BOB)).len(), 1);
    assert!(
        sent(&devices.events(PHONE)).is_empty(),
        "the later copy is no news to the sender"
    );
    assert!(devices.at(PHONE).pending_deposits().unwrap().is_empty());
}

#[test]
fn a_message_sent_again_raises_its_sent_event_again() {
    let mut devices = acquainted();
    let bob = person("bob");
    let id = devices.at(PHONE).send_text(&bob, "once").unwrap();
    devices.settle();
    devices.forget_events();
    devices
        .at(PHONE)
        .resend(&bob, &id, &"once".into(), None, now_ms())
        .unwrap();
    devices.settle();
    assert_eq!(sent(&devices.events(PHONE)), [id]);
    for device in [LAPTOP, BOB, TABLET] {
        assert!(texts(&devices.events(device)).is_empty(), "kept once");
    }
}

#[test]
fn what_the_user_does_in_a_chat_shows_on_their_other_device() {
    let mut devices = acquainted();
    let theirs = devices
        .at(BOB)
        .send_text(&person("alice"), "read me")
        .unwrap();
    devices.settle();
    devices.forget_events();
    let bob = person("bob");
    let phone = devices.at(PHONE);
    let mine = phone.send_text(&bob, "tpyo").unwrap();
    let edit = phone.edit_text(&bob, &mine, "typo", None).unwrap();
    phone
        .mark_read(&bob, std::slice::from_ref(&theirs))
        .unwrap();
    phone.send_reaction(&bob, &theirs, Some("👍")).unwrap();
    phone.set_ephemeral(&bob, true).unwrap();
    let deletion = phone.delete_for_everyone(&bob, &mine).unwrap();
    phone.set_typing(&bob, true).unwrap();
    devices.settle();

    let actions = own_actions(devices.events(LAPTOP));
    assert!(actions.iter().all(|(id, _)| *id == conversation("bob")));
    let actions: Vec<_> = actions.into_iter().map(|(_, action)| action).collect();
    assert!(matches!(&actions[0], OwnAction::Message { message_id, .. } if *message_id == mine));
    assert_eq!(
        actions[1..],
        [
            OwnAction::MessageEdited {
                edit_id: edit,
                message_id: mine.clone(),
                text: "typo".into()
            },
            OwnAction::Read {
                message_ids: vec![theirs.clone()]
            },
            OwnAction::Reaction {
                message_id: theirs,
                reaction: Some("👍".into())
            },
            OwnAction::EphemeralChanged { enabled: true },
            OwnAction::MessageDeleted {
                deletion_id: deletion,
                message_id: mine
            },
        ]
    );
}

#[test]
fn a_relay_change_reaches_the_users_other_devices_and_every_device_of_a_contact() {
    let mut devices = acquainted();
    let new = "wss://new.relay.example/ws".to_owned();
    devices.at(PHONE).set_relays(vec![new.clone()]).unwrap();
    devices.settle();
    let phone = devices.at(PHONE).mailbox_address();
    for (device, to) in [(LAPTOP, "bob"), (BOB, "alice"), (TABLET, "alice")] {
        devices.at(device).send_text(&person(to), "hello").unwrap();
        let deposits = devices.at(device).pending_deposits().unwrap();
        let relays: Vec<_> = deposits
            .iter()
            .filter(|deposit| deposit.recipient == phone)
            .map(|deposit| deposit.relay_url.clone())
            .collect();
        assert_eq!(relays, std::slice::from_ref(&new), "{device}");
    }
    assert!(
        devices.at(PHONE).may_leave("wss://relay.example/ws"),
        "every device acknowledged the new card"
    );
}

#[test]
fn copies_for_the_users_own_devices_are_marked_so_they_travel_apart() {
    let mut devices = acquainted();
    let laptop = devices.at(LAPTOP).mailbox_address();
    devices
        .at(PHONE)
        .send_text(&person("bob"), "hello")
        .unwrap();
    let deposits = devices.at(PHONE).pending_deposits().unwrap();
    assert_eq!(deposits.len(), 3);
    for deposit in deposits {
        assert_eq!(deposit.to_own_device, deposit.recipient == laptop);
    }
}

#[test]
fn someone_with_no_account_is_one_device_and_the_users_other_device_gets_a_copy() {
    let mut devices = Devices::of(&["alice", "alice"]);
    let dir = tempfile::tempdir().unwrap();
    let mut carol = client(dir.path(), "Carol", "wss://c.relay.example/ws");
    let phone = devices.at(PHONE);
    let to_carol = phone
        .add_contact(&card::qr_payload(&carol.card().unwrap()), true)
        .unwrap();
    let phone_card = card::qr_payload(&phone.card().unwrap());
    carol.add_contact(&phone_card, true).unwrap();
    phone.send_text(&to_carol, "hello").unwrap();
    let to_carol_only = |deposit: &Deposit| !deposit.to_own_device;
    let mut heard = Vec::new();
    for _ in 0..4 {
        let phone = devices.at(PHONE);
        for deposit in phone
            .pending_deposits()
            .unwrap()
            .iter()
            .filter(|d| to_carol_only(d))
        {
            carol.receive(&decode(deposit));
            phone.deposit_confirmed(&deposit.item_id);
        }
        heard.extend(drain(&mut carol));
        for deposit in carol.pending_deposits().unwrap() {
            devices.at(PHONE).receive(&decode(&deposit));
            carol.deposit_confirmed(&deposit.item_id);
        }
    }
    assert_eq!(heard.iter().filter_map(message).count(), 1);
    assert_eq!(
        texts(&heard)[0].0,
        devices.id(PHONE),
        "filed under the device"
    );

    devices.settle();
    let events = own_actions(devices.events(LAPTOP));
    let with_carol = hex_id(&carol);
    assert!(events.iter().all(|(id, _)| *id == with_carol));
    assert!(
        events.iter().any(
            |(_, action)| matches!(action, OwnAction::Message { text, .. } if text == "hello")
        )
    );
    let laptop = devices.at(LAPTOP);
    let known = laptop.resolve("carol").unwrap();
    assert_eq!(
        known.trust,
        TrustLevel::Unverified,
        "verified on the phone only"
    );
}
