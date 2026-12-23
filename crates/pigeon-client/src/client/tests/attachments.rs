// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Messages that carry attachments, in process: what a sender may send, what
//! the receiver's host is handed, and where a group's blobs go.

use pigeon_core::{SigningKeypair, SigningPublicKey};

use super::coordinator::{create_group, create_group_on, trio};
use super::devices::{Devices, person};
use super::group_world::device;
use super::*;
use crate::attachment::{Attachment, AttachmentError};
use crate::client::group::group_event;

fn photo(relay_url: &str) -> Attachment {
    let pointer = proto::AttachmentPointer {
        relay_url: relay_url.into(),
        chunk_locators: vec![vec![0x3c; 32]],
        key: vec![0x11; 32],
        size: 10,
        media_type: "image/png".into(),
        file_name: "dot.png".into(),
        width: 1,
        height: 1,
        thumbnail: vec![0x89, 0x50],
        ..Default::default()
    };
    Attachment::from_bytes(&pointer.encode_to_vec()).unwrap()
}

fn attachments_of(bodies: &[EventBody]) -> Vec<(String, Vec<Attachment>)> {
    bodies
        .iter()
        .filter_map(|body| match body {
            EventBody::Message {
                text, attachments, ..
            } => Some((text.clone(), attachments.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_photo_with_no_text_reaches_the_recipients_host_with_its_pointer() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    let photo = photo("wss://b.relay.example/ws");
    alice
        .send_message(
            &to_bob,
            &Draft::from("").attaching(vec![photo.clone()]),
            None,
            None,
        )
        .unwrap();
    alice
        .send_message(
            &to_bob,
            &Draft::from("two of them").attaching(vec![photo.clone(), photo.clone()]),
            None,
            None,
        )
        .unwrap();
    let received = deliver(&mut alice, &mut bob);
    assert_eq!(
        attachments_of(&received),
        vec![
            (String::new(), vec![photo.clone()]),
            ("two of them".into(), vec![photo.clone(), photo]),
        ]
    );
}

#[test]
fn a_message_with_neither_text_nor_attachment_is_refused() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    assert!(matches!(
        alice.send_message(&to_bob, &"  ".into(), None, None),
        Err(ClientError::NotAllowed(_))
    ));
    assert!(alice.pending_deposits().unwrap().is_empty());
}

#[test]
fn a_message_request_cannot_carry_an_attachment() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let to_bob = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), false)
        .unwrap();
    let key_package = alice.pending_deposits().unwrap().len();
    assert!(matches!(
        alice.send_message(
            &to_bob,
            &Draft::from("hi").attaching(vec![photo("wss://b.relay.example/ws")]),
            None,
            None
        ),
        Err(ClientError::NotAllowed(_))
    ));
    assert_eq!(alice.pending_deposits().unwrap().len(), key_package);
}

#[test]
fn a_contacts_blobs_go_to_their_mailbox_on_their_card_relays() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (alice, bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    let (recipient, relays) = alice.blob_route(&to_bob).unwrap();
    assert_eq!(recipient, bob.mailbox_address());
    assert_eq!(relays, vec!["wss://b.relay.example/ws".to_string()]);
}

#[test]
fn a_person_who_has_not_written_yet_has_a_blob_route_from_their_list() {
    let mut devices = Devices::of(&["alice", "bob", "bob"]);
    let (phone, tablet) = (
        devices.at(1).mailbox_address(),
        devices.at(2).mailbox_address(),
    );
    let bob = person("bob");
    let alice = devices.at(0);
    assert!(
        matches!(alice.blob_route(&bob), Err(AttachmentError::Client(_))),
        "the user has not added this person"
    );

    alice.add_person(&bob).unwrap();
    assert!(alice.contacts().is_empty());

    let (recipient, relays) = alice.blob_route(&bob).unwrap();
    assert!([phone, tablet].contains(&recipient));
    assert_eq!(relays, vec!["wss://relay.example/ws".to_string()]);
}

#[test]
fn a_contact_whose_only_phone_was_replaced_has_a_blob_route_to_the_next_one() {
    let mut devices = Devices::of(&["alice", "bob"]);
    devices.at(0).add_person(&person("bob")).unwrap();
    devices.at(1).add_person(&person("alice")).unwrap();
    devices.at(0).send_text(&person("bob"), "hello").unwrap();
    devices.settle();
    let old_phone = devices.at(0).contacts()[0].clone();

    let next = devices.join("bob");
    let list = devices.list_of("bob", 2, |_| 2, |index| index == next);
    devices.publish(&list);

    let mailbox = devices.at(next).mailbox_address();
    let alice = devices.at(0);
    alice.send_text(&old_phone, "to the next phone").unwrap();
    assert_eq!(alice.blob_route(&old_phone).unwrap().0, mailbox);
}

#[test]
fn a_contact_whose_chat_never_opened_has_no_blob_route() {
    let dir = tempfile::tempdir().unwrap();
    let alice = client(dir.path(), "Alice", "wss://a.relay.example/ws");
    let stranger = Contact {
        member_id: hex::encode([7; 48]),
        name: "Nobody".into(),
        relays: vec!["wss://n.relay.example/ws".into()],
        relationship: Relationship::Contact,
        trust: TrustLevel::Unverified,
        preferred_relay: None,
        account: None,
    };
    assert!(matches!(
        alice.blob_route(&stranger),
        Err(AttachmentError::Client(_) | AttachmentError::NoRelay)
    ));
}

#[test]
fn a_group_blob_is_signed_for_every_other_member_on_the_group_relay() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let group = hex::encode(group_id);

    let route = alice.group_blob_route(&group).unwrap();
    assert_eq!(route.readers, 2);
    assert_eq!(
        route.relay_url,
        "wss://groups.relay.example",
        "the group names it {}",
        alice.group(&group).unwrap().relay_url
    );
    let authorization = alice
        .sign_group_blob_put(pigeon_core::GroupId::from_bytes(group_id), [0x3c; 32], 2)
        .unwrap();
    assert_eq!(authorization.coordination_id, coordination_id);

    let photo = photo(&route.relay_url);
    assert!(
        alice
            .send_group_message(
                &group,
                &Draft::from("").attaching(vec![photo.clone()]),
                None,
                None
            )
            .is_ok()
    );
    assert!(matches!(
        alice.send_group_message(&group, &"".into(), None, None),
        Err(ClientError::NotAllowed(_))
    ));
}

#[test]
fn another_members_group_photo_reaches_the_host_with_its_pointer() {
    let me = SigningKeypair::from_seed(&[1; 32]).public_key();
    let them: SigningPublicKey = SigningKeypair::from_seed(&[2; 32]).public_key();
    let photo = photo("wss://groups.relay.example/ws");
    let received = proto::app_event::Body::GroupMessageReceived(proto::GroupMessageReceived {
        sender_person_id: Vec::new(),
        group_id: vec![7; 32],
        message_id: "0".repeat(32),
        sender_identity: them.to_vec(),
        body: Vec::new(),
        reply_to_message_id: String::new(),
        epoch: 3,
        attachments: vec![photo.pointer().to_proto()],
        link_preview: None,
    });
    assert!(matches!(
        group_event(received, &device(me)),
        Some(EventBody::GroupMessage { text, attachments, .. })
            if text.is_empty() && attachments == vec![photo]
    ));
}

#[test]
fn attachments_are_fetched_only_from_relays_that_already_know_this_user() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    create_group(&mut alice, &mut [&mut bob, &mut carol], &key);

    let allowed = |bob: &mut Client, url: &str| match bob.check_blob_relay(url) {
        Ok(()) => true,
        Err(AttachmentError::UnknownRelay(host)) => {
            assert!(url.contains(&host), "{host}");
            false
        }
        Err(error) => panic!("{error}"),
    };
    assert!(allowed(&mut bob, "wss://b.relay.example/ws"));
    assert!(allowed(&mut bob, "wss://groups.relay.example"));
    for refused in [
        "wss://a.relay.example/ws",
        "wss://tracker.example/ws",
        "ws://b.relay.example/ws",
    ] {
        assert!(!allowed(&mut bob, refused), "{refused}");
    }

    bob.set_relays(vec!["wss://new.relay.example/ws".into()])
        .unwrap();
    settle(&mut alice, &mut bob);
    bob.forget_moves();
    assert!(bob.relay_drained("wss://b.relay.example/ws").unwrap());
    drop(bob);
    let mut bob = reopen(dirs[1].path());
    assert!(
        allowed(&mut bob, "wss://b.relay.example/ws"),
        "a photo uploaded before the move stays readable"
    );
    assert!(allowed(&mut bob, "wss://new.relay.example/ws"));
    for relay in &mut bob.directory.known_relays {
        relay.left_at_ms = relay.left_at_ms.map(|left| left - 61 * 24 * 3600 * 1000);
    }
    assert!(!allowed(&mut bob, "wss://b.relay.example/ws"));
}

#[test]
fn a_group_photo_stays_readable_after_the_group_moves_to_another_relay() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (_alice, mut bob, _carol) = trio(&dirs);
    bob.directory
        .known_relays
        .push(crate::directory::KnownRelay {
            url: "https://old-group.example".into(),
            left_at_ms: None,
        });
    bob.note_relays().unwrap();
    assert!(bob.check_blob_relay("wss://old-group.example").is_ok());
}

#[test]
fn a_group_on_an_https_relay_takes_attachments() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let relay = "https://groups.relay.example";
    let (group_id, _) = create_group_on(relay, &mut alice, &mut [&mut bob], &key);
    let route = alice.group_blob_route(&hex::encode(group_id)).unwrap();
    assert_eq!(route.relay_url, "wss://groups.relay.example");
    photo(&route.relay_url);
    assert!(bob.check_blob_relay(&route.relay_url).is_ok());
}

#[test]
fn an_attachment_is_fetched_from_a_relay_another_of_the_users_devices_reads() {
    let [alice, phone, tablet] = [0, 1, 2];
    let first = "wss://tablet.example/ws";
    let mut devices = Devices::of(&["alice", "bob", "bob"]);
    assert!(devices.at(phone).check_blob_relay(first).is_err());

    devices.at(tablet).set_relays(vec![first.into()]).unwrap();
    let list = devices.list("bob", 2, |_| 1);
    devices.publish(&list);
    assert!(devices.at(phone).check_blob_relay(first).is_ok());
    assert!(
        devices.at(alice).check_blob_relay(first).is_err(),
        "a contact's relay does not know Alice"
    );

    let second = "wss://moved.example/ws";
    devices.at(tablet).set_relays(vec![second.into()]).unwrap();
    let list = devices.list("bob", 3, |_| 1);
    devices.publish(&list);
    devices.reopen(phone);
    for relay in [first, second] {
        assert!(devices.at(phone).check_blob_relay(relay).is_ok(), "{relay}");
    }
}
