// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Attachments over a real relay's `/blob/ws` behind a real post-quantum TLS
//! proxy: a photo and a multi-chunk file in a 1:1 chat, a photo two group
//! members fetch, and a blob whose fetches are used up.

use pigeon_client::attachment::AttachmentError;
use pigeon_client::event::EventBody;
use pigeon_core::{AccountName, ContactCard, DeviceList, ListedDevice, SigningKeypair};
use pigeon_e2e::attachment::{content, fetch, file, receive, send, send_to_group};
use pigeon_e2e::group::{self, GroupId};
use pigeon_e2e::scenario::{is_delivered, is_message, pair};
use pigeon_e2e::{Peer, World};

const PHOTO_BYTES: usize = 300 * 1024;
/// Three chunks: two full and a padded tail.
const FILE_BYTES: usize = 2 * 1024 * 1024 + 123_457;

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_photo_and_a_multi_chunk_file_cross_the_relay_intact() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);

    let photo = content(PHOTO_BYTES);
    let (photo_id, _) = send(
        &alice,
        "Bob",
        "the beach",
        &photo,
        &file("image/jpeg", "beach.jpg"),
    );
    let report = content(FILE_BYTES);
    let (report_id, _) = send(
        &alice,
        "Bob",
        "",
        &report,
        &file("application/pdf", "report.pdf"),
    );

    let (text, attachments) = receive(&mut bob, &photo_id);
    assert_eq!(text, "the beach");
    let [received] = attachments.as_slice() else {
        panic!("one attachment, got {attachments:?}");
    };
    assert_eq!(
        (received.media_type(), received.file_name()),
        ("image/jpeg", Some("beach.jpg"))
    );
    assert_eq!(received.size(), PHOTO_BYTES as u64);
    assert!(fetch(&bob, received).unwrap() == photo, "the photo differs");

    let (text, attachments) = receive(&mut bob, &report_id);
    assert_eq!(text, "");
    let [received] = attachments.as_slice() else {
        panic!("one attachment, got {attachments:?}");
    };
    assert_eq!(received.file_name(), Some("report.pdf"));
    assert!(fetch(&bob, received).unwrap() == report, "the file differs");

    for id in [&photo_id, &report_id] {
        alice.expect(
            "the message's Sent event",
            |b| matches!(b, EventBody::Sent { message_id } if message_id == id),
        );
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_contacts_attachment_lasts_three_fetches_for_each_device_two_people_can_list() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);

    let photo = content(10_000);
    let (id, _) = send(&alice, "Bob", "", &photo, &file("image/png", "dot.png"));
    let (_, attachments) = receive(&mut bob, &id);
    let readers = 2 * most_listed_devices() - 1;
    for _ in 0..3 * readers {
        assert!(fetch(&bob, &attachments[0]).unwrap() == photo);
    }
    let error = fetch(&bob, &attachments[0]).unwrap_err();
    assert!(matches!(error, AttachmentError::Missing), "{error:?}");
}

/// How many devices a directory may list for one account.
fn most_listed_devices() -> usize {
    let device = |seed: u8| ListedDevice {
        card: ContactCard::new(
            &SigningKeypair::from_seed(&[seed; 32]).public_key(),
            "device",
            Vec::new(),
        )
        .expect("card"),
        added_version: 1,
    };
    let account = AccountName::new("Example Accounts", "bob").expect("account");
    (1..=u8::MAX)
        .take_while(|count| {
            let devices = (0..*count).map(device).collect();
            DeviceList::new(account.clone(), 1, 1_700_000_000_000, devices).is_ok()
        })
        .count()
}

/// Alice is paired with Bob and Carol and has made a group of the three on
/// the world's relay that everyone joined.
fn birds(world: &World) -> ([Peer; 3], GroupId) {
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    let mut carol = world.peer("Carol");
    pair(&mut alice, &mut bob);
    alice.add(&carol.card(), true);
    carol.add(&alice.card(), true);
    carol.go_online();
    alice.send("Carol", "first");
    carol.expect("Alice's first message", |b| is_message(b, "Alice", "first"));
    alice.expect("Carol's receipt", |b| is_delivered(b, "Carol"));
    let group = group::create(&mut alice, &mut [&mut bob, &mut carol], &world.relay_url());
    ([alice, bob, carol], group)
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn two_group_members_fetch_the_same_photo_from_the_group_relay() {
    let world = World::start();
    let ([alice, mut bob, mut carol], group) = birds(&world);

    let photo = content(PHOTO_BYTES + 1_000_000);
    let (id, sent) = send_to_group(
        &alice,
        &group,
        "from the hike",
        &photo,
        &file("image/heic", "hike.heic"),
    );
    for member in [&mut bob, &mut carol] {
        let (text, attachments) = receive(member, &id);
        assert_eq!(text, "from the hike");
        assert_eq!(attachments, std::slice::from_ref(&sent));
        assert!(
            fetch(member, &attachments[0]).unwrap() == photo,
            "{} fetched different bytes",
            member.name()
        );
    }
}
