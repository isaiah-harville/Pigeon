// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! People with several devices, stated by a host's signed device lists, over a
//! real relay (ADR 0018).

use std::time::Duration;

use pigeon_client::attachment::Attachment;
use pigeon_client::directory::conversation_id;
use pigeon_client::event::{DeviceChange, EventBody, OwnAction, PersonEvent};
use pigeon_core::{
    AccountName, ContactCard, DeviceList, ListedDevice, PersonId, PinnedDirectory, SigningKeypair,
};
use pigeon_e2e::attachment::{content, fetch, file, receive, send as send_file};
use pigeon_e2e::{Peer, World};

const DIRECTORY: &str = "Example Accounts";
/// Opening a chat between two devices of one user takes two envelopes and the
/// copy a third, and each waits up to 30 seconds.
const OWN_DEVICE_DEADLINE: Duration = Duration::from_secs(120);

fn directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[200; 32])
}

fn account(name: &str) -> AccountName {
    AccountName::new(DIRECTORY, name).expect("account")
}

fn person(name: &str) -> PersonId {
    account(name).person_id()
}

/// A device of `name`'s that is online and signed in.
fn device(world: &World, label: &str, name: &str) -> Peer {
    device_on(world, label, name, &world.relay_url())
}

fn device_on(world: &World, label: &str, name: &str, relay_url: &str) -> Peer {
    let mut peer = world.peer_on(label, &[relay_url.to_owned()]);
    {
        let key = directory_key().public_key();
        let mut client = peer.client();
        client.pin_directory(PinnedDirectory::new(DIRECTORY, vec![key]).expect("pin"));
        client.set_account(name).expect("set account");
    }
    peer.go_online();
    peer
}

/// `devices` with the version of the list that first held each.
fn signed_list(name: &str, version: u64, devices: &[(&Peer, u64)]) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|(device, added_version)| ListedDevice {
            card: ContactCard::decode(&device.client().card().expect("card")).expect("card"),
            added_version: *added_version,
        })
        .collect();
    DeviceList::new(account(name), version, 1_700_000_000_000, devices)
        .expect("list")
        .sign(&directory_key())
        .encode()
}

fn give(list: &[u8], peers: &[&Peer]) {
    for peer in peers {
        peer.client().apply_device_list(list).expect("list");
        peer.kick();
    }
}

fn add(peer: &Peer, name: &str) {
    peer.client().add_person(&person(name)).expect("add person");
    peer.kick();
}

fn send(from: &Peer, to: &str, text: &str) -> String {
    let id = from.client().send_text(&person(to), text).expect("send");
    from.kick();
    id
}

fn says(from: &str, text: &str) -> impl Fn(&EventBody) -> bool {
    let (from, text) = (conversation_id(&person(from)), text.to_owned());
    move |body| {
        matches!(body, EventBody::Message { from: sender, text: said, .. }
            if sender.conversation_id == from && *said == text)
    }
}

fn is_copy(with: &str, text: &str) -> impl Fn(&EventBody) -> bool {
    let (with, text) = (conversation_id(&person(with)), text.to_owned());
    move |body| {
        matches!(body, EventBody::Person(PersonEvent::OwnDevice {
            conversation_id, action: OwnAction::Message { text: said, .. }, ..
        }) if *conversation_id == with && *said == text)
    }
}

fn devices_changed(check: impl Fn(&DeviceChange) -> bool) -> impl Fn(&EventBody) -> bool {
    move |body| {
        matches!(body, EventBody::Person(PersonEvent::DevicesChanged { change, .. })
            if check(change))
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_message_reaches_every_device_of_both_people() {
    let world = World::start();
    let mut phone = device(&world, "Alice's phone", "alice");
    let mut laptop = device(&world, "Alice's laptop", "alice");
    let mut bobs_phone = device(&world, "Bob's phone", "bob");
    let mut tablet = device(&world, "Bob's tablet", "bob");
    let everyone = [&phone, &laptop, &bobs_phone, &tablet];
    let alice = signed_list("alice", 1, &[(&phone, 1), (&laptop, 1)]);
    let bob = signed_list("bob", 1, &[(&bobs_phone, 1), (&tablet, 1)]);
    give(&alice, &everyone);
    give(&bob, &everyone);
    add(&phone, "bob");
    for device in [&bobs_phone, &tablet] {
        add(device, "alice");
    }

    let id = send(&phone, "bob", "hello, both");
    for device in [&mut bobs_phone, &mut tablet] {
        device.expect("Alice's message", says("alice", "hello, both"));
    }
    phone.expect(
        "one relay's receipt",
        |body| matches!(body, EventBody::Sent { message_id } if *message_id == id),
    );
    laptop.expect_within(
        OWN_DEVICE_DEADLINE,
        "a copy of what the phone sent",
        is_copy("bob", "hello, both"),
    );

    send(&tablet, "alice", "from the tablet");
    for device in [&mut phone, &mut laptop] {
        device.expect("the tablet's message", says("bob", "from the tablet"));
    }
    bobs_phone.expect_within(
        OWN_DEVICE_DEADLINE,
        "a copy of what the tablet sent",
        is_copy("alice", "from the tablet"),
    );
    assert_eq!(
        phone
            .recorded()
            .iter()
            .filter(|event| says("bob", "from the tablet")(&event.body))
            .count(),
        1
    );
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_device_joins_and_leaves_mid_chat_and_a_rejected_one_gets_nothing() {
    let world = World::start();
    let mut alice = device(&world, "Alice", "alice");
    let mut phone = device(&world, "Phone", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&alice, &phone]);
    give(&signed_list("bob", 1, &[(&phone, 1)]), &[&alice, &phone]);
    add(&alice, "bob");
    add(&phone, "alice");
    send(&alice, "bob", "one device");
    phone.expect("the first message", says("alice", "one device"));
    send(&phone, "alice", "hi");
    alice.expect("Bob's answer", says("bob", "hi"));

    let mut watch = device(&world, "Watch", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&watch]);
    let list = signed_list("bob", 2, &[(&phone, 1), (&watch, 2)]);
    give(&list, &[&alice, &phone, &watch]);
    add(&watch, "alice");
    let watch_id = watch.member_id();
    alice.expect(
        "the added device",
        devices_changed(|change| change.added == [watch_id.clone()]),
    );
    send(&alice, "bob", "two devices");
    for device in [&mut phone, &mut watch] {
        device.expect("the next message", says("alice", "two devices"));
    }
    send(&watch, "alice", "from the watch");
    alice.expect("the watch's message", says("bob", "from the watch"));

    give(
        &signed_list("bob", 3, &[(&phone, 1)]),
        &[&alice, &phone, &watch],
    );
    send(&alice, "bob", "one again");
    phone.expect("a message after the removal", says("alice", "one again"));

    let mut stranger = device(&world, "Stranger", "bob");
    give(&signed_list("alice", 1, &[(&alice, 1)]), &[&stranger]);
    let list = signed_list("bob", 4, &[(&phone, 1), (&stranger, 4)]);
    give(&list, &[&alice, &phone, &stranger]);
    add(&stranger, "alice");
    let stranger_id = stranger.client().member_id();
    phone.client().reject_device(&stranger_id).expect("reject");
    send(&phone, "alice", "that device is not mine");
    alice.expect("the warning", says("bob", "that device is not mine"));
    let rejected = stranger.member_id();
    alice.expect(
        "the rejected device",
        devices_changed(|change| change.rejected == [rejected.clone()]),
    );
    send(&alice, "bob", "for Bob alone");
    phone.expect("the last message", says("alice", "for Bob alone"));

    for (device, text) in [(&mut watch, "one again"), (&mut stranger, "for Bob alone")] {
        let got = device.recorded().iter();
        assert_eq!(got.filter(|e| says("alice", text)(&e.body)).count(), 0);
    }
}

/// The attachments of the message `id` that another of `peer`'s user's devices
/// sent.
fn copied_attachments(peer: &mut Peer, id: &str) -> Vec<Attachment> {
    let attachments = |body: &EventBody| match body {
        EventBody::Person(PersonEvent::OwnDevice {
            action:
                OwnAction::Message {
                    message_id,
                    attachments,
                    ..
                },
            ..
        }) if message_id == id => Some(attachments.clone()),
        _ => None,
    };
    peer.expect_within(
        OWN_DEVICE_DEADLINE,
        "a copy of the file's message",
        |body| attachments(body).is_some(),
    );
    peer.recorded()
        .iter()
        .find_map(|event| attachments(&event.body))
        .expect("the host recorded the copy it was handed")
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_file_reaches_five_devices_of_two_people_on_two_relays() {
    let world = World::start();
    let other_relay = world.another_relay("the-watchs-relay");
    let mut phone = device(&world, "Alice's phone", "alice");
    let mut laptop = device(&world, "Alice's laptop", "alice");
    let mut bobs = [
        device(&world, "Bob's phone", "bob"),
        device(&world, "Bob's tablet", "bob"),
        device(&world, "Bob's desktop", "bob"),
        device_on(&world, "Bob's watch", "bob", &other_relay.url()),
    ];
    let alice = signed_list("alice", 1, &[(&phone, 1), (&laptop, 1)]);
    let bob = signed_list("bob", 1, &bobs.each_ref().map(|device| (device, 1)));
    for list in [&alice, &bob] {
        give(list, &[&phone, &laptop]);
        give(list, &bobs.each_ref());
    }
    add(&phone, "bob");
    for device in &bobs {
        add(device, "alice");
    }
    send(&bobs[0], "alice", "send me the file");
    phone.expect("Bob's message", says("bob", "send me the file"));

    let report = content(1_500_000);
    let (id, _) = send_file(
        &phone,
        "Bob's phone",
        "here it is",
        &report,
        &file("application/pdf", "report.pdf"),
    );
    for device in &mut bobs {
        let (_, attachments) = receive(device, &id);
        assert!(fetch(device, &attachments[0]).expect("fetch the file") == report);
    }
    let attachments = copied_attachments(&mut laptop, &id);
    assert!(fetch(&laptop, &attachments[0]).expect("fetch the file") == report);
}
