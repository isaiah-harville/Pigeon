// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A message to a person reaches each of their devices, and the sender's
//! other devices get a copy (ADR 0018).

mod common;

use common::chat::*;
use common::devices::*;
use common::directory::*;
use common::{checkpoint, snapshot};
use pigeon_core::{ClientCommand, DirectoryError, Error, PersonId, wire_proto as proto};
use prost::Message;
use proto::app_event::Body;
use proto::direct_application::Body as Application;

const PHONE: u8 = 1;
const LAPTOP: u8 = 2;
const BOB: u8 = 3;
const BOB_TABLET: u8 = 4;

fn alice_and_bob() -> Devices {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB, BOB_TABLET])]);
    devices.add(&[PHONE, LAPTOP], "bob");
    devices.add(&[BOB, BOB_TABLET], "alice");
    devices
}

#[test]
fn a_message_reaches_every_device_of_both_people_once() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    devices.send(PHONE, "bob", "m2", "again").unwrap();
    devices.settle();

    assert_eq!(devices.texts(BOB), from_them(&["hello", "again"]));
    assert_eq!(devices.texts(BOB_TABLET), from_them(&["hello", "again"]));
    let copy = |text: &str| (person_hex("bob"), text.to_owned());
    assert_eq!(devices.texts(LAPTOP), [copy("hello"), copy("again")]);
    assert!(devices.texts(PHONE).is_empty());
    assert!(devices.refused.is_empty(), "{:?}", devices.refused);
}

#[test]
fn an_answer_from_any_device_reaches_every_device() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    devices
        .send(BOB_TABLET, "alice", "m2", "from the tablet")
        .unwrap();
    devices.settle();

    for device in [PHONE, LAPTOP] {
        let texts = devices.texts(device);
        assert_eq!(texts.last(), from_them(&["from the tablet"]).last());
    }
    assert_eq!(
        devices.texts(BOB).last().unwrap(),
        &(person_hex("alice"), "from the tablet".into())
    );
}

#[test]
fn a_strangers_message_is_a_request_on_every_device_and_waits_for_consent() {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB, BOB_TABLET])]);
    devices.add(&[PHONE], "bob");
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    devices.send(PHONE, "bob", "m2", "anyone?").unwrap();
    devices.settle();
    for device in [BOB, BOB_TABLET] {
        assert_eq!(devices.texts(device), from_them(&["hello"]));
    }

    devices.add(&[BOB], "alice");
    assert_eq!(devices.texts(BOB), from_them(&["anyone?"]));
    devices.send(BOB, "alice", "m3", "here").unwrap();
    devices.settle();
    devices.send(PHONE, "bob", "m4", "good").unwrap();
    devices.settle();
    let cards: Vec<_> = devices
        .events(BOB)
        .into_iter()
        .filter_map(|event| match event {
            Body::DirectApplicationReceived(received) => Some(received.sender_contact_card),
            _ => None,
        })
        .collect();
    assert_eq!(cards, [Vec::<u8>::new()], "Bob has written back");
}

#[test]
fn a_message_introduces_only_its_sender() {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP]), ("bob", &[BOB])]);
    devices.add(&[PHONE], "bob");
    let refused = devices.run(PHONE, |id| {
        let body = application("m1", message("hello"));
        let card = device(LAPTOP, 1).card.encode();
        ClientCommand::send_to_person(id, person("bob"), body, vec![], card)
    });
    assert!(matches!(refused, Err(Error::InvalidSignature)));
}

#[test]
fn copies_to_own_devices_raise_no_alert_and_the_first_copy_keeps_the_message_id() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();

    devices.send(PHONE, "bob", "m2", "again").unwrap();
    let laptop = device(LAPTOP, 1).card.mailbox_address().to_vec();
    let items = snapshot(devices.client(PHONE)).pending_outbound;
    assert_eq!(items.len(), 3);
    for item in &items {
        let is_own = item.destination == laptop;
        assert_eq!(
            item.delivery() == proto::OutboundDelivery::Quiet,
            is_own,
            "{}",
            item.item_id
        );
        assert_eq!(item.item_id.contains("#own"), is_own);
    }
    assert_eq!(items.iter().filter(|item| item.item_id == "m2").count(), 1);
}

#[test]
fn receipts_and_typing_stay_between_the_two_people_and_read_receipts_do_not() {
    let mut devices = alice_and_bob();
    devices.send(BOB, "alice", "m1", "hello").unwrap();
    devices.settle();
    for device in [PHONE, LAPTOP, BOB, BOB_TABLET] {
        devices.events(device);
    }
    let bodies = [
        Application::Acknowledgement(proto::DirectAcknowledgement {
            message_id: "m1".into(),
        }),
        Application::ReadReceipt(proto::DirectReadReceipt {
            message_ids: vec!["m1".into()],
        }),
        Application::Typing(proto::DirectTyping { typing: true }),
    ];
    for (index, body) in bodies.into_iter().enumerate() {
        devices
            .run(PHONE, |id| {
                let body = application(&format!("r{index}"), body);
                ClientCommand::send_to_person(id, person("bob"), body, vec![], vec![])
            })
            .unwrap();
        devices.settle();
    }

    let mut ids = |device| -> Vec<_> {
        devices
            .events(device)
            .into_iter()
            .filter_map(|event| match event {
                Body::DirectApplicationReceived(received) => {
                    Some(received.application?.application_id)
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(ids(BOB), ["r0", "r1", "r2"]);
    assert_eq!(ids(BOB_TABLET), ["r0", "r1", "r2"]);
    assert_eq!(ids(LAPTOP), ["r1"]);
}

#[test]
fn a_device_added_mid_chat_gets_later_messages_and_a_removed_one_gets_none() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "one").unwrap();
    devices.settle();
    devices.join(5, "bob");
    devices.publish(&signed("alice", 1, &[(PHONE, 1), (LAPTOP, 1)]));
    devices.add(&[5], "alice");
    devices.publish(&signed("bob", 2, &[(BOB, 1), (BOB_TABLET, 1), (5, 2)]));

    devices.send(PHONE, "bob", "m2", "two").unwrap();
    devices.settle();
    assert_eq!(devices.texts(5), from_them(&["two"]));
    let change = &changes(&devices.events(PHONE))[0];
    assert_eq!(change.added, [member(5).as_bytes().to_vec()]);

    devices.publish(&signed("bob", 3, &[(BOB, 1), (5, 2)]));
    devices.send(PHONE, "bob", "m3", "three").unwrap();
    devices.settle();
    assert_eq!(devices.texts(5), from_them(&["three"]));
    assert_eq!(devices.texts(BOB_TABLET), from_them(&["one", "two"]));
    let removed = member(BOB_TABLET).as_bytes().to_vec();
    assert_eq!(changes(&devices.events(PHONE))[0].removed, [removed]);
    let held = checkpoint(devices.client(PHONE)).pairwise_contacts;
    assert!(
        !held
            .iter()
            .any(|c| c.member_id == member(BOB_TABLET).as_bytes())
    );
}

#[test]
fn a_new_device_that_writes_first_brings_the_list_that_names_it() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "one").unwrap();
    devices.settle();
    devices.events(PHONE);
    devices.join(5, "bob");
    let next = signed("bob", 2, &[(BOB, 1), (BOB_TABLET, 1), (5, 2)]);
    devices.give(5, &next).unwrap();
    devices
        .give(5, &signed("alice", 1, &[(PHONE, 1), (LAPTOP, 1)]))
        .unwrap();
    devices.add(&[5], "alice");

    devices.send(5, "alice", "m2", "from a new phone").unwrap();
    devices.settle();

    let events = devices.events(PHONE);
    assert_eq!(changes(&events)[0].added, [member(5).as_bytes().to_vec()]);
    let received = events.iter().find_map(|event| match event {
        Body::DirectApplicationReceived(received) => Some(received),
        _ => None,
    });
    let PersonId::Account(bob) = person("bob") else {
        unreachable!()
    };
    assert_eq!(received.unwrap().sender_person_id, bob);
}

#[test]
fn someone_who_lists_another_persons_device_gets_nothing_shown_on_it() {
    let mut devices = Devices::of(&[("alice", &[PHONE]), ("bob", &[BOB]), ("eve", &[5, BOB])]);
    devices.add(&[PHONE], "eve");
    devices.add(&[BOB], "alice");

    devices.send(PHONE, "eve", "m1", "for Eve").unwrap();
    devices.settle();

    assert!(devices.texts(BOB).is_empty());
    assert!(matches!(devices.refused[0], (BOB, Error::InvalidSignature)));
}

#[test]
fn a_copy_that_claims_a_conversation_counts_only_from_an_own_device() {
    let mut devices = alice_and_bob();
    devices.send(BOB, "alice", "m1", "hello").unwrap();
    devices.settle();
    devices.events(PHONE);
    // What a changed client could send: Bob's own text, as Alice's copy.
    let mut state = checkpoint(devices.client(BOB));
    let payload = proto::PairwisePayload {
        version: 3,
        body: Some(proto::pairwise_payload::Body::DirectApplication(
            application("m2", message("not from Alice")),
        )),
        ..Default::default()
    }
    .encode_to_vec();
    state.waiting_payloads = vec![proto::WaitingPayload {
        waiting_id: vec![1; 16],
        payload,
    }];
    let phone = state
        .pairwise_contacts
        .iter_mut()
        .find(|contact| contact.member_id == member(PHONE).as_bytes())
        .unwrap();
    phone.queued = vec![proto::QueuedPairwisePayload {
        item_id: "m2".into(),
        waiting_id: vec![1; 16],
        conversation_id: "aa".into(),
        person_id: match person("alice") {
            PersonId::Account(id) => id.to_vec(),
            PersonId::Device(_) => unreachable!("an account names a person"),
        },
        ..Default::default()
    }];
    let mut lying = launched(state, BOB);
    let sent = lying
        .execute(ClientCommand::acknowledge_effects("go", vec![], vec![]).unwrap())
        .unwrap();

    let refused = apply(devices.client(PHONE), "lie", &envelopes(&sent)[0]);
    assert!(
        matches!(refused, Err(Error::InvalidSignature)),
        "{refused:?}"
    );
    assert!(devices.texts(PHONE).is_empty());
}

#[test]
fn a_person_must_be_added_first_and_have_a_device() {
    let mut devices = Devices::of(&[("alice", &[PHONE]), ("bob", &[BOB])]);
    let refusal = |result: Result<_, Error>| match result {
        Err(Error::Directory(error)) => error,
        _ => panic!("expected a refusal"),
    };
    assert_eq!(
        refusal(devices.send(PHONE, "bob", "m1", "hi")),
        DirectoryError::NotAContact
    );
    assert_eq!(
        refusal(devices.send(PHONE, "carol", "m2", "hi")),
        DirectoryError::NoList
    );
    devices.add(&[PHONE], "bob");
    devices.publish(&signed("bob", 2, &[]));
    assert_eq!(
        refusal(devices.send(PHONE, "bob", "m3", "hi")),
        DirectoryError::NoDevices
    );
}

#[test]
fn a_contact_without_a_directory_gets_one_message_and_own_devices_a_copy() {
    let mut devices = Devices::of(&[("alice", &[PHONE, LAPTOP])]);
    let mut carol = client(BOB);
    let to_carol = envelopes(&register(
        devices.client(PHONE),
        "adds-carol",
        card(&carol, "Carol"),
        proto::PairwiseRelationship::Contact,
    ));
    let mut to_alice = envelopes(&register(
        &mut carol,
        "adds-alice",
        device(PHONE, 1).card.encode(),
        proto::PairwiseRelationship::Contact,
    ));
    to_alice.extend(pump(&mut carol, "carol-in", &to_carol));
    let answers = pump(devices.client(PHONE), "phone-in", &to_alice);
    pump(&mut carol, "carol-welcome", &answers);
    common::fixtures::acknowledge_all(devices.client(PHONE), "setup");

    devices
        .run(PHONE, |id| {
            let to = PersonId::Device(member(BOB));
            ClientCommand::send_to_person(
                id,
                to,
                application("m1", message("hi Carol")),
                vec![],
                vec![],
            )
        })
        .unwrap();
    let sent = snapshot(devices.client(PHONE)).pending_outbound;
    let to_carol = sent.iter().find(|item| item.item_id == "m1").unwrap();
    let output = apply(&mut carol, "m1", &to_carol.payload).unwrap();
    assert_eq!(received_texts(&output), ["hi Carol"]);

    devices.settle();
    let carol: String = member(BOB)
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(devices.texts(LAPTOP), [(carol, "hi Carol".into())]);
}

#[test]
fn sending_again_repeats_nothing_for_a_device_whose_copy_still_waits() {
    let mut devices = alice_and_bob();
    devices.send(PHONE, "bob", "m1", "hello").unwrap();
    devices.settle();
    devices.unreachable.insert(BOB_TABLET);
    devices.send(PHONE, "bob", "m2", "again").unwrap();
    devices.settle();
    let waiting = snapshot(devices.client(PHONE)).pending_outbound.len();

    devices.send(PHONE, "bob", "m2", "again").unwrap();
    devices.settle();
    assert_eq!(
        snapshot(devices.client(PHONE)).pending_outbound.len(),
        waiting
    );
    devices.unreachable.clear();
    devices.settle();
    assert_eq!(devices.texts(BOB), from_them(&["hello", "again"]));
    assert_eq!(devices.texts(BOB_TABLET), from_them(&["hello", "again"]));
}

#[test]
fn an_ephemeral_chat_is_ephemeral_on_the_users_other_devices_too() {
    let mut devices = alice_and_bob();
    let on = Application::EphemeralState(proto::DirectEphemeralState { enabled: true });
    devices
        .run(PHONE, |step| {
            ClientCommand::send_to_person(
                step,
                person("bob"),
                application("e1", on),
                vec![],
                vec![],
            )
        })
        .unwrap();
    devices.settle();
    assert!(devices.events(LAPTOP).iter().any(|event| matches!(
        event,
        Body::DirectApplicationReceived(received)
            if received.conversation_id == person_hex("bob")
                && matches!(received.application.as_ref().and_then(|a| a.body.as_ref()),
                    Some(Application::EphemeralState(state)) if state.enabled)
    )));
}
