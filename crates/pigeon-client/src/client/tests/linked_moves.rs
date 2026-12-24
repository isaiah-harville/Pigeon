// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking for someone who used an app before: keys in the host's key store,
//! an imported state, and a move to a new phone (ADR 0022, ADR 0023).

use super::app_state;
use super::devices::Devices;
use super::host_keys::{DeviceKeys, VAULT_KEY, hosted};
use super::*;
use crate::vault::Secret;

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;

fn world() -> Devices {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.forget_events();
    devices
}

fn says(devices: &mut Devices, text: &str) {
    let alice = devices.at(BOB).resolve("alice").unwrap();
    devices.at(BOB).send_text(&alice, text).unwrap();
    devices.settle();
}

#[test]
fn a_device_whose_keys_the_host_holds_links_another_with_its_root_key() {
    let mut devices = world();
    let dir = tempfile::tempdir().unwrap();
    let keys = DeviceKeys::new(9);
    drop(devices.take(PHONE));
    devices.put(PHONE, hosted(dir.path(), &keys, "Alice 0"));
    devices.read_linked();
    devices.link(PHONE, TABLET);
    assert_eq!(devices.linked(TABLET).len(), 2);
    let tablet = devices.member(TABLET);
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.linked(TABLET), []);
}

#[test]
fn someone_who_used_the_app_before_links_a_tablet_and_keeps_what_they_had() {
    let alice = app_state::fixture().alice;
    let dir = tempfile::tempdir().unwrap();
    let mut devices = world();
    drop(devices.take(PHONE));
    devices.put(PHONE, alice.import(dir.path(), &alice.store()).unwrap());
    devices.read_linked();
    let before = devices.at(PHONE).contacts().to_vec();
    let groups = devices.at(PHONE).groups().unwrap().len();

    devices.link(PHONE, TABLET);

    assert_eq!(devices.at(PHONE).contacts(), before);
    assert_eq!(before[0].trust, TrustLevel::VerifiedInPerson);
    assert_eq!(devices.at(PHONE).groups().unwrap().len(), groups);
    let told = devices.at(TABLET).resolve("bob").unwrap();
    assert_eq!(told.member_id, before[0].member_id);
    assert_eq!(told.trust, TrustLevel::Unverified);
    assert!(!devices.at(TABLET).blocked().is_empty());
}

#[test]
fn a_linked_phone_that_moves_to_a_new_one_stays_the_same_device() {
    let mut devices = world();
    devices.link(PHONE, TABLET);
    let both = devices.linked(PHONE);
    let state = devices.at(PHONE).export_state().unwrap();
    let tablet = devices.member(TABLET);
    assert!(matches!(
        devices.at(PHONE).unlink_device(&tablet, &[]),
        Err(ClientError::Exported)
    ));
    let dir = tempfile::tempdir().unwrap();
    let moved = Client::import_state(dir.path(), Secret::HostKey(&VAULT_KEY), None, &state);
    drop(devices.take(PHONE));
    devices.put(PHONE, moved.unwrap());
    devices.forget_events();

    assert_eq!(devices.linked(PHONE), both);
    says(&mut devices, "to both");
    assert_eq!(texts(&devices.events(PHONE)), ["to both"]);
    assert_eq!(texts(&devices.events(TABLET)), ["to both"]);
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.linked(TABLET), []);
}

#[test]
fn a_link_that_was_under_way_ends_when_the_phone_moves() {
    let mut devices = world();
    let offer = devices.at(TABLET).offer_link().unwrap();
    devices.at(PHONE).scan_link(&offer.text).unwrap();
    devices.settle();
    let state = devices.at(PHONE).export_state().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let moved = Client::import_state(dir.path(), Secret::HostKey(&VAULT_KEY), None, &state);
    drop(devices.take(PHONE));
    devices.put(PHONE, moved.unwrap());
    devices.settle();
    assert_eq!(devices.linked(PHONE), []);
    devices.link(PHONE, TABLET);
    assert_eq!(devices.linked(TABLET).len(), 2);
}
