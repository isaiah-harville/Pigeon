// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{
    AccountName, ContactCard, DeviceList, DirectoryError, Error as CoreError, ListedDevice,
    PersonId, PinnedDirectory, SigningKeypair,
};

use super::*;
use crate::directory::TrustLevel;

const DIRECTORY: &str = "Example Accounts";

fn directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[200; 32])
}

fn account(name: &str) -> AccountName {
    AccountName::new(DIRECTORY, name).unwrap()
}

/// `client` as the host opens it: pinned, and told whose device it is.
fn signed_in(client: &mut Client, name: &str) {
    pin(client);
    client.set_account(name).unwrap();
}

fn pin(client: &mut Client) {
    let key = directory_key().public_key();
    client.pin_directory(PinnedDirectory::new(DIRECTORY, vec![key]).unwrap());
}

/// What the directory hands out for `name`: its devices, all listed since the
/// first version.
fn list(name: &str, version: u64, devices: &[&Client]) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|device| ListedDevice {
            card: ContactCard::decode(&device.card().unwrap()).unwrap(),
            added_version: 1,
        })
        .collect();
    DeviceList::new(account(name), version, 1_700_000_000_000, devices)
        .unwrap()
        .sign(&directory_key())
        .encode()
}

fn vouch(host: &mut Client, owner: &Client, name: &str) -> Contact {
    let attestation = Attestation::new(&owner.card().unwrap(), DIRECTORY, name).unwrap();
    host.add_vouched_contact(&attestation).unwrap()
}

fn sorted(mut members: Vec<MemberId>) -> Vec<MemberId> {
    members.sort();
    members
}

#[test]
fn a_listed_device_joins_its_person_with_its_first_message() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut alice = client(dirs[0].path(), "Alice", "wss://a.relay.example/ws");
    let mut phone = client(dirs[1].path(), "Phone", "wss://b.relay.example/ws");
    let tablet = client(dirs[2].path(), "Tablet", "wss://b.relay.example/ws");
    signed_in(&mut alice, "alice");
    signed_in(&mut phone, "bob");
    vouch(&mut alice, &phone, "bob");
    let to_alice = vouch(&mut phone, &alice, "alice");

    let bob = alice
        .apply_device_list(&list("bob", 1, &[&phone, &tablet]))
        .unwrap();
    assert_eq!(
        sorted(bob.effective_devices()),
        sorted(vec![phone.member_id(), tablet.member_id()])
    );
    assert!(!bob.speaks_through(&phone.member_id()));

    phone.send_text(&to_alice, "it is me").unwrap();
    settle(&mut phone, &mut alice);

    let bob = alice.person(&bob.id()).unwrap().unwrap();
    assert!(bob.speaks_through(&phone.member_id()));
    assert!(!bob.speaks_through(&tablet.member_id()));
}

#[test]
fn a_list_changes_no_contact_trust_block_or_delivery() {
    let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut alice = client(dirs[0].path(), "Alice", "wss://a.relay.example/ws");
    let phone = client(dirs[1].path(), "Phone", "wss://b.relay.example/ws");
    let tablet = client(dirs[2].path(), "Tablet", "wss://b.relay.example/ws");
    let blocked = client(dirs[3].path(), "Blocked", "wss://b.relay.example/ws");
    pin(&mut alice);
    let contact = vouch(&mut alice, &phone, "bob");
    alice.mark_verified(&contact.member_id).unwrap();
    let refused = alice
        .add_contact(&card::qr_payload(&blocked.card().unwrap()), false)
        .unwrap();
    alice.block(&refused).unwrap();
    let contacts = alice.contacts().to_vec();
    let queued = |client: &Client| -> Vec<_> {
        let deposits = client.pending_deposits().unwrap();
        deposits
            .into_iter()
            .map(|deposit| deposit.item_id)
            .collect()
    };
    let before = queued(&alice);

    alice
        .apply_device_list(&list("bob", 1, &[&phone, &tablet, &blocked]))
        .unwrap();

    assert_eq!(alice.contacts(), contacts);
    assert_eq!(alice.contacts()[0].trust, TrustLevel::VerifiedInPerson);
    assert_eq!(alice.blocked().len(), 1);
    assert_eq!(queued(&alice), before);
    assert!(drain(&mut alice).is_empty());

    alice.send_text(&contact, "to the phone").unwrap();
    let destinations: Vec<_> = alice
        .pending_deposits()
        .unwrap()
        .iter()
        .map(|deposit| deposit.recipient)
        .collect();
    assert!(
        destinations.iter().all(|to| *to == phone.mailbox_address()),
        "a message goes to the device it is sent to"
    );
}

#[test]
fn a_vouched_account_is_a_person_of_one_device_until_a_list_names_more() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut alice = client(dirs[0].path(), "Alice", "wss://a.relay.example/ws");
    let phone = client(dirs[1].path(), "Phone", "wss://b.relay.example/ws");
    let tablet = client(dirs[2].path(), "Tablet", "wss://b.relay.example/ws");
    vouch(&mut alice, &phone, "bob");
    drop(alice);

    let mut alice = reopen(dirs[0].path());
    let id = account("bob").person_id();
    let bob = alice.person(&id).unwrap().unwrap();
    assert_eq!(bob.effective_devices(), [phone.member_id()]);
    assert!(bob.speaks_through(&phone.member_id()));
    assert!(bob.list().is_none());

    pin(&mut alice);
    let listed = alice
        .apply_device_list(&list("bob", 1, &[&tablet, &phone]))
        .unwrap();
    assert_eq!(listed.id(), id, "the person is the same one");
    assert_eq!(
        listed.effective_devices(),
        [phone.member_id(), tablet.member_id()],
        "the vouched device is the older one"
    );
    drop(alice);
    let alice = reopen(dirs[0].path());
    assert_eq!(alice.person(&id).unwrap().unwrap(), listed);
}

#[test]
fn a_contact_without_an_account_is_a_person_too() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (alice, bob) = paired(a_dir.path(), b_dir.path());
    let id = PersonId::Device(bob.member_id());
    let person = alice.person(&id).unwrap().unwrap();
    assert_eq!(person.effective_devices(), [bob.member_id()]);
    assert_eq!(alice.person(&account("bob").person_id()).unwrap(), None);
}

#[test]
fn refused_lists_say_what_is_wrong() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let phone = client(b_dir.path(), "Phone", "wss://b.relay.example/ws");
    let refusal = |alice: &mut Client, list: &[u8]| match alice.apply_device_list(list) {
        Err(ClientError::Core(CoreError::Directory(error))) => error,
        other => panic!("expected a directory error, got {other:?}"),
    };
    let first = list("bob", 2, &[&phone]);

    assert_eq!(refusal(&mut alice, &first), DirectoryError::NotPinned);
    pin(&mut alice);
    alice.apply_device_list(&first).unwrap();
    alice.apply_device_list(&first).unwrap();
    assert_eq!(
        refusal(&mut alice, &list("bob", 1, &[&phone])),
        DirectoryError::Older {
            held: 2,
            offered: 1
        }
    );
    assert_eq!(
        refusal(&mut alice, &list("bob", 2, &[])),
        DirectoryError::Conflict { version: 2 }
    );
    let mut forged = list("bob", 3, &[]);
    forged[20] ^= 1;
    assert_eq!(refusal(&mut alice, &forged), DirectoryError::Untrusted);
}

#[test]
fn a_device_names_its_account_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut phone = client(dir.path(), "Phone", "wss://b.relay.example/ws");
    assert_eq!(phone.account().unwrap(), None);
    signed_in(&mut phone, "bob");
    drop(phone);

    let mut phone = reopen(dir.path());
    assert_eq!(phone.account().unwrap(), Some(account("bob")));
    signed_in(&mut phone, "bob");
    assert!(phone.set_account("carol").is_err());
    assert!(matches!(
        phone.set_account("bob\u{202E}"),
        Err(ClientError::InvalidAttestation { .. })
    ));
}
