// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;

use pigeon_core::{AccountName, ContactCard, DeviceList, ListedDevice, SigningKeypair};
use pigeon_ffi::sdk::{
    DirectoryAccount, LinkStep, MemberRef, MessagingClient, MessagingConfig, MessagingError,
    Person, PinnedDirectory, directory_key_id,
};
use tempfile::TempDir;

const DIRECTORY: &str = "Example Accounts";
const RELAY: &str = "wss://relay.invalid/ws";
const NOW: i64 = 1_700_000_000_000;

fn key(seed: u8) -> SigningKeypair {
    SigningKeypair::from_seed(&[seed; 32])
}

fn public(seed: u8) -> Vec<u8> {
    key(seed).public_key().as_slice().to_vec()
}

fn pin(client: &MessagingClient, seeds: &[u8]) {
    client
        .pin_directory(PinnedDirectory {
            name: DIRECTORY.into(),
            keys: seeds.iter().map(|seed| public(*seed)).collect(),
        })
        .unwrap();
}

fn create(home: &TempDir, name: &str) -> Arc<MessagingClient> {
    let config = MessagingConfig {
        storage_dir: home.path().join(name).to_string_lossy().into_owned(),
        passphrase: "a passphrase".into(),
        relay_ca_file: None,
    };
    let client = MessagingClient::create(config, name.into(), vec![RELAY.into()]).unwrap();
    pin(&client, &[200]);
    client
}

fn list(seed: u8, account: &str, version: u64, devices: &[(&MessagingClient, u64)]) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|(device, added_version)| ListedDevice {
            card: ContactCard::decode(&device.card().unwrap()).unwrap(),
            added_version: *added_version,
        })
        .collect();
    DeviceList::new(
        AccountName::new(DIRECTORY, account).unwrap(),
        version,
        NOW,
        devices,
    )
    .unwrap()
    .sign(&key(seed))
    .encode()
}

fn account(name: &str) -> DirectoryAccount {
    DirectoryAccount {
        directory: DIRECTORY.into(),
        account: name.into(),
    }
}

fn shown(person: &Person) -> Vec<(&str, Option<u64>, bool)> {
    let devices = person.devices.iter();
    devices
        .map(|device| {
            (
                device.name.as_str(),
                device.added_version,
                device.is_rejected,
            )
        })
        .collect()
}

#[test]
fn a_signed_list_shows_the_person_and_their_devices_oldest_first() {
    let home = tempfile::tempdir().unwrap();
    let [ada, tablet, phone] = ["Ada", "Tablet", "Phone"].map(|name| create(&home, name));

    let bob = ada
        .apply_device_list(list(200, "bob", 3, &[(&phone, 3), (&tablet, 1)]))
        .unwrap();

    assert_eq!(bob.account, Some(account("bob")));
    assert_eq!(bob.person_id, account("bob").person_id().unwrap());
    assert_eq!(
        shown(&bob),
        [("Tablet", Some(1), false), ("Phone", Some(3), false)]
    );
    assert_eq!(bob.devices[1].member_id, phone.member_id());
    assert!(!bob.devices[1].is_confirmed, "the phone has said nothing");
    assert!(!bob.is_verified);
    let held = bob.list.clone().unwrap();
    assert_eq!((held.version, held.issued_at_ms), (3, NOW));
    assert_eq!(held.digest.len(), 64);
    assert_eq!(ada.person(bob.person_id.clone()).unwrap(), Some(bob));
    let nobody = account("nobody").person_id().unwrap();
    assert_eq!(ada.person(nobody).unwrap(), None);
}

#[test]
fn a_refused_list_says_what_a_host_must_do_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let [ada, phone, tablet] = ["Ada", "Phone", "Tablet"].map(|name| create(&home, name));
    let held = ada
        .apply_device_list(list(200, "bob", 2, &[(&phone, 1)]))
        .unwrap();

    let forged = ada.apply_device_list(list(201, "bob", 3, &[(&tablet, 3)]));
    assert!(
        matches!(forged, Err(MessagingError::Untrusted { .. })),
        "{forged:?}"
    );
    let stale = ada.apply_device_list(list(200, "bob", 1, &[(&phone, 1)]));
    assert!(
        matches!(stale, Err(MessagingError::Outdated { .. })),
        "{stale:?}"
    );
    let conflict = ada.apply_device_list(list(200, "bob", 2, &[(&tablet, 1)]));
    assert!(
        matches!(conflict, Err(MessagingError::Invalid { .. })),
        "{conflict:?}"
    );
    let again = ada.apply_device_list(list(200, "bob", 2, &[(&phone, 1)]));
    assert_eq!(again.unwrap(), held);
}

#[test]
fn a_directory_changes_keys_while_both_are_pinned() {
    let home = tempfile::tempdir().unwrap();
    let [ada, phone] = ["Ada", "Phone"].map(|name| create(&home, name));
    ada.apply_device_list(list(200, "bob", 1, &[(&phone, 1)]))
        .unwrap();

    pin(&ada, &[200, 201]);
    ada.apply_device_list(list(201, "bob", 2, &[(&phone, 1)]))
        .unwrap();
    pin(&ada, &[201]);

    let old = ada.apply_device_list(list(200, "bob", 3, &[(&phone, 1)]));
    assert!(matches!(old, Err(MessagingError::Untrusted { .. })));
    ada.apply_device_list(list(201, "bob", 3, &[(&phone, 1)]))
        .unwrap();
}

#[test]
fn a_pinned_directory_needs_one_or_two_real_keys() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    for keys in [vec![], vec![public(1); 2], vec![vec![7; 32]]] {
        let refused = ada.pin_directory(PinnedDirectory {
            name: DIRECTORY.into(),
            keys,
        });
        assert!(
            matches!(refused, Err(MessagingError::Invalid { .. })),
            "{refused:?}"
        );
    }
    assert!(matches!(
        directory_key_id(vec![7; 32]),
        Err(MessagingError::Invalid { .. })
    ));
    assert_eq!(directory_key_id(public(200)).unwrap().len(), 64);
}

#[test]
fn a_device_keeps_the_account_it_was_given() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    assert_eq!(ada.account().unwrap(), None);

    ada.set_account("ada".into()).unwrap();
    ada.set_account("ada".into()).unwrap();

    assert_eq!(ada.account().unwrap(), Some(account("ada")));
    assert!(matches!(
        ada.set_account("bob".into()),
        Err(MessagingError::Refused { .. })
    ));
}

#[test]
fn a_person_is_written_to_once_the_user_added_them() {
    let home = tempfile::tempdir().unwrap();
    let [ada, phone] = ["Ada", "Phone"].map(|name| create(&home, name));
    ada.set_account("ada".into()).unwrap();
    let bob = account("bob").person_id().unwrap();
    assert!(matches!(
        ada.add_person(bob.clone()),
        Err(MessagingError::Refused { .. })
    ));
    ada.apply_device_list(list(200, "bob", 1, &[(&phone, 1)]))
        .unwrap();
    assert!(matches!(
        ada.send_text(bob.clone(), "too early".into(), None),
        Err(MessagingError::Refused { .. })
    ));

    ada.add_person(bob.clone()).unwrap();

    let sent = ada.send_text(bob.clone(), "hello".into(), None).unwrap();
    ada.edit_text(bob.clone(), sent, "hello, Bob".into(), None)
        .unwrap();
    assert_eq!(
        ada.lists_to_refresh(bob.clone()).unwrap(),
        [account("ada")],
        "Bob's list is fresh, and this user's own was never given"
    );
    ada.remove_person(bob.clone()).unwrap();
    assert!(ada.send_text(bob, "gone".into(), None).is_err());
}

#[test]
fn a_block_covers_the_person_until_it_is_lifted_by_their_id() {
    let home = tempfile::tempdir().unwrap();
    let [ada, phone] = ["Ada", "Phone"].map(|name| create(&home, name));
    let bob = account("bob").person_id().unwrap();
    ada.apply_device_list(list(200, "bob", 1, &[(&phone, 1)]))
        .unwrap();
    ada.add_person(bob.clone()).unwrap();

    ada.block_person(bob.clone(), "Bob".into()).unwrap();

    let blocked = ada.blocked().unwrap();
    assert_eq!(blocked[0].name, "Bob");
    assert_eq!(blocked[0].account, Some(account("bob")));
    assert!(ada.is_blocked(bob.clone()).unwrap());
    assert!(ada.is_blocked(phone.member_id()).unwrap());
    assert!(ada.send_text(bob.clone(), "hello".into(), None).is_err());

    ada.unblock(bob.clone()).unwrap();
    assert!(!ada.is_blocked(bob).unwrap());
    assert!(ada.blocked().unwrap().is_empty());
}

#[test]
fn a_block_of_someone_with_no_devices_is_named_by_its_conversation() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let ids = ["bob", "eve"].map(|name| {
        ada.apply_device_list(list(200, name, 1, &[])).unwrap();
        let id = account(name).person_id().unwrap();
        ada.block_person(id.clone(), name.into()).unwrap();
        id
    });
    let blocked = ada.blocked().unwrap();
    assert!(blocked.iter().all(|entry| entry.member_id.is_empty()));
    assert!(!ada.is_blocked(String::new()).unwrap());
    assert!(ada.unblock(String::new()).is_err());

    ada.unblock(ids[1].clone()).unwrap();

    let left: Vec<_> = ada.blocked().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].conversation_id, ids[0]);
}

#[test]
fn unblocking_a_device_leaves_the_block_of_the_person_it_belongs_to() {
    let home = tempfile::tempdir().unwrap();
    let [ada, phone] = ["Ada", "Phone"].map(|name| create(&home, name));
    let bob = account("bob").person_id().unwrap();
    ada.apply_device_list(list(200, "bob", 1, &[(&phone, 1)]))
        .unwrap();
    ada.block_person(bob.clone(), "Bob".into()).unwrap();
    ada.block(phone.member_id(), Some("Phone".into())).unwrap();
    assert_eq!(ada.blocked().unwrap().len(), 2);

    ada.unblock(phone.member_id()).unwrap();

    let left = ada.blocked().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].conversation_id, bob);
}

#[test]
fn only_a_device_the_account_had_first_can_call_another_not_mine() {
    let home = tempfile::tempdir().unwrap();
    let [phone, unknown] = ["Phone", "Unknown"].map(|name| create(&home, name));
    let first = list(200, "ada", 1, &[(&phone, 1)]);
    let second = list(200, "ada", 2, &[(&phone, 1), (&unknown, 2)]);
    for device in [&phone, &unknown] {
        device.set_account("ada".into()).unwrap();
        device.apply_device_list(first.clone()).unwrap();
        device.apply_device_list(second.clone()).unwrap();
    }

    assert!(matches!(
        unknown.reject_device(phone.member_id()),
        Err(MessagingError::Refused { .. })
    ));
    phone.reject_device(unknown.member_id()).unwrap();

    let me = phone
        .person(account("ada").person_id().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        shown(&me),
        [("Phone", Some(1), false), ("Unknown", Some(2), true)]
    );
}

#[test]
fn a_contact_with_no_account_is_filed_under_their_member_id() {
    let home = tempfile::tempdir().unwrap();
    let [ada, bob] = ["Ada", "Bob"].map(|name| create(&home, name));
    let contact = ada.add_contact(bob.card_link().unwrap(), false).unwrap();
    assert_eq!(contact.account, None);
    assert_eq!(contact.conversation_id, bob.member_id());
}

#[test]
fn a_group_member_is_shown_as_the_person_when_known() {
    let member = |person_id: Option<&str>| MemberRef {
        member_id: "device".into(),
        person_id: person_id.map(Into::into),
        is_me: false,
    };
    assert_eq!(member(Some("person")).author(), "person");
    assert_eq!(member(None).author(), "device");
}

#[test]
fn a_change_of_a_group_this_client_is_not_in_cannot_be_refused() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let signer = directory_key_id(public(1)).unwrap();
    assert!(matches!(
        ada.refuse_group_change("ab".repeat(32), signer),
        Err(MessagingError::Unknown { .. })
    ));
}

#[test]
fn a_new_device_offers_a_link_until_it_is_cancelled_or_has_an_account() {
    let home = tempfile::tempdir().unwrap();
    let tablet = create(&home, "Tablet");
    assert!(tablet.offer_link().is_err());
    tablet.read_linked_devices().unwrap();
    let offer = tablet.offer_link().unwrap();
    let pending = tablet.pending_link().unwrap().unwrap();
    assert_eq!(pending.step, LinkStep::Connecting);
    assert_eq!(pending.device, None);
    assert_eq!(pending.expires_at_ms, offer.expires_at_ms);

    let phone = create(&home, "Phone");
    phone.read_linked_devices().unwrap();
    assert!(phone.scan_link_as_new(offer.text.clone()).is_err());
    let shown = phone.offer_link_as_existing().unwrap();
    assert!(tablet.scan_link(shown.text).is_err());
    phone.scan_link(offer.text).unwrap();
    let scanned = phone.pending_link().unwrap().unwrap();
    assert_eq!(scanned.device, Some(tablet.member_id()));
    assert_eq!(scanned.name, "Tablet");
    assert!(phone.confirm_link(tablet.member_id()).is_err());
    let named = phone.confirm_link("tablet".into());
    assert!(matches!(named, Err(MessagingError::Invalid { .. })));
    assert_eq!(phone.linked_devices().unwrap(), []);

    tablet.cancel_link().unwrap();
    assert_eq!(tablet.pending_link().unwrap(), None);
    tablet.set_account("alice".into()).unwrap();
    assert!(tablet.offer_link().is_err());
}
