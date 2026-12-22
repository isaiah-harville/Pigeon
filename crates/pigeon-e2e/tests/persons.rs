// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! An account with two devices, stated by a host's signed device list, over a
//! real relay (ADR 0018).

use pigeon_client::client::Client;
use pigeon_core::{
    AccountName, ContactCard, DeviceList, ListedDevice, PinnedDirectory, SigningKeypair,
};
use pigeon_e2e::scenario::is_message;
use pigeon_e2e::{Peer, World};

const DIRECTORY: &str = "Example Accounts";

fn directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[200; 32])
}

fn sign_in(client: &mut Client, account: &str) {
    let key = directory_key().public_key();
    client.pin_directory(PinnedDirectory::new(DIRECTORY, vec![key]).expect("pin"));
    client.set_account(account).expect("set account");
}

fn signed_list(account: &str, version: u64, devices: &[&Peer]) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|device| ListedDevice {
            card: ContactCard::decode(&device.client().card().expect("card")).expect("card"),
            added_version: 1,
        })
        .collect();
    let account = AccountName::new(DIRECTORY, account).expect("account");
    DeviceList::new(account, version, 1_700_000_000_000, devices)
        .expect("list")
        .sign(&directory_key())
        .encode()
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn listed_devices_join_a_person_as_they_write_and_a_removed_one_leaves() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut phone = world.peer("Phone");
    let mut tablet = world.peer("Tablet");
    sign_in(&mut alice.client(), "alice");
    sign_in(&mut phone.client(), "bob");
    sign_in(&mut tablet.client(), "bob");
    let alices_card = alice.client().card().expect("card");
    for device in [&phone, &tablet] {
        let card = device.client().card().expect("card");
        alice.vouch(&card, DIRECTORY, "bob");
        device.vouch(&alices_card, DIRECTORY, "alice");
    }
    for peer in [&mut alice, &mut phone, &mut tablet] {
        peer.go_online();
    }
    let (phone_id, tablet_id) = (phone.client().member_id(), tablet.client().member_id());
    let list = signed_list("bob", 1, &[&phone, &tablet]);
    let bob = alice.client().apply_device_list(&list).expect("list");
    assert_eq!(bob.effective_devices().len(), 2);
    assert!(!bob.speaks_through(&phone_id) && !bob.speaks_through(&tablet_id));

    phone.send("Alice", "from the phone");
    alice.expect("the phone's message", |b| {
        is_message(b, "Phone", "from the phone")
    });
    tablet.send("Alice", "from the tablet");
    alice.expect("the tablet's message", |b| {
        is_message(b, "Tablet", "from the tablet")
    });
    let bob = alice
        .client()
        .person(&bob.id())
        .expect("read")
        .expect("Bob");
    assert!(bob.speaks_through(&phone_id) && bob.speaks_through(&tablet_id));

    alice.send("Phone", "for one device");
    phone.expect("Alice's message", |b| {
        is_message(b, "Alice", "for one device")
    });
    alice.send("Tablet", "for the other");
    tablet.expect("Alice's next message", |b| {
        is_message(b, "Alice", "for the other")
    });
    assert!(!tablet.recorded().iter().any(|event| is_message(
        &event.body,
        "Alice",
        "for one device"
    )));

    let list = signed_list("bob", 2, &[&phone]);
    let bob = alice.client().apply_device_list(&list).expect("list");
    assert_eq!(bob.effective_devices(), [phone_id]);
    assert!(!bob.speaks_through(&tablet_id));
}
