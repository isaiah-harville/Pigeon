// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linking when the device the user has shows the QR code (ADR 0023).

use super::devices::Devices;
use crate::client::LinkStep;

const PHONE: usize = 0;
const MAC: usize = 1;
const MALLORY: usize = 2;

/// Alice's new phone, the computer she already has, and somebody else.
fn world() -> Devices {
    let mut devices = Devices::alone(&["Alice", "Alice", "Mallory"]);
    devices.read_linked();
    devices
}

fn scan(devices: &mut Devices, text: &str) {
    devices.at(PHONE).scan_link_as_new(text).unwrap();
    devices.settle();
}

#[test]
fn a_device_that_cannot_scan_shows_the_code_and_the_new_one_scans_it() {
    let mut devices = world();
    devices.befriend(MAC, MALLORY);
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);

    let code = devices.shown_code(PHONE);
    assert_eq!(devices.step(MAC), Some(LinkStep::EnterCode));
    let phone = devices.member(PHONE);
    assert!(devices.at(MAC).confirm_link(&phone).is_err());
    devices.at(MAC).enter_link_code(&code).unwrap();
    assert_eq!(devices.step(MAC), Some(LinkStep::Connecting));
    assert!(devices.at(MAC).confirm_link(&phone).is_err());
    devices.settle();
    assert_eq!(devices.step(MAC), Some(LinkStep::Confirm));
    assert_eq!(devices.step(PHONE), Some(LinkStep::Finishing));
    assert_eq!(devices.linked(MAC), []);
    devices.at(MAC).confirm_link(&phone).unwrap();
    devices.settle();

    let both = [devices.member(MAC), phone];
    assert_eq!(devices.linked(MAC), both);
    assert_eq!(devices.linked(PHONE), both);
    assert_eq!(devices.pending(PHONE), None);
    assert_eq!(devices.at(PHONE).contacts()[0].name, "Mallory 2");
}

#[test]
fn someone_who_scans_the_code_first_is_linked_only_with_the_code_on_their_own_screen() {
    let mut devices = world();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    devices.at(MALLORY).scan_link_as_new(&offer.text).unwrap();
    devices.settle();
    scan(&mut devices, &offer.text);

    assert_eq!(devices.step(PHONE), Some(LinkStep::Connecting));
    let mallory = devices.member(MALLORY);
    for left in [2, 1, 0] {
        assert!(devices.at(MAC).enter_link_code("1111 2222 3333").is_err());
        assert!(devices.at(MAC).confirm_link(&mallory).is_err());
        assert_eq!(devices.pending(MAC).is_some(), left > 0);
    }
    devices.settle();
    assert_eq!(devices.pending(MALLORY), None);
    assert_eq!(devices.linked(MAC), []);
}

#[test]
fn neither_kind_of_code_is_read_as_the_other() {
    let mut devices = world();
    let by_new = devices.at(PHONE).offer_link().unwrap();
    assert!(devices.at(MAC).scan_link_as_new(&by_new.text).is_err());
    let by_existing = devices.at(MAC).offer_link_as_existing().unwrap();
    assert!(devices.at(PHONE).scan_link(&by_existing.text).is_err());
    assert!(devices.at(MAC).scan_link_as_new(&by_existing.text).is_err());
    let as_contact = devices.at(PHONE).add_contact(&by_existing.text, true);
    assert!(as_contact.is_err());
}

#[test]
fn a_new_device_that_scanned_can_still_cancel_and_link_again() {
    let mut devices = world();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);
    devices.at(PHONE).cancel_link().unwrap();
    devices.settle();
    assert_eq!(devices.pending(MAC), None);
    assert_eq!(devices.linked(MAC), []);

    devices.link(MAC, PHONE);
    assert_eq!(devices.linked(MAC).len(), 2);
}

#[test]
fn a_linked_device_scans_no_code_to_join_and_a_removed_one_neither() {
    let mut devices = world();
    devices.link(MAC, PHONE);
    let offer = devices.at(MALLORY).offer_link_as_existing().unwrap();
    assert!(devices.at(PHONE).scan_link_as_new(&offer.text).is_err());
    let phone = devices.member(PHONE);
    devices.at(MAC).unlink_device(&phone, &[]).unwrap();
    devices.settle();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    assert!(devices.at(PHONE).scan_link_as_new(&offer.text).is_err());
}

#[test]
fn a_new_device_whose_code_was_not_typed_is_still_free_to_join_another_person() {
    let mut devices = world();
    let offer = devices.at(MALLORY).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);
    devices.shown_code(PHONE);
    devices.at(PHONE).cancel_link().unwrap();
    devices.settle();

    devices.link(PHONE, MAC);
    assert_eq!(devices.linked(MAC).len(), 2);
}

#[test]
fn a_device_in_use_joins_nobody_by_scanning_and_links_the_other_way() {
    let mut devices = world();
    devices.befriend(PHONE, MALLORY);
    let mallory = devices.at(PHONE).contacts()[0].clone();
    devices.at(PHONE).block(&mallory).unwrap();
    assert!(devices.at(PHONE).contacts().is_empty());
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    assert!(devices.at(PHONE).scan_link_as_new(&offer.text).is_err());
    assert_eq!(devices.pending(PHONE), None);
    devices.link(PHONE, MAC);
    assert_eq!(devices.linked(PHONE).len(), 2);
}

#[test]
fn a_new_device_stops_waiting_when_the_other_one_refuses_it() {
    let mut devices = world();
    devices.agree(MAC, PHONE);
    let phone = devices.member(PHONE);
    devices.at(MAC).confirm_link(&phone).unwrap();
    devices.at(PHONE).cancel_link().unwrap();
    devices.settle();
    assert_eq!(devices.linked(MAC).len(), 2);
    assert_eq!(devices.linked(PHONE), []);

    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);
    assert_eq!(devices.pending(MAC), None);
    assert_eq!(devices.pending(PHONE), None);
}

#[test]
fn a_new_device_scans_no_device_that_the_user_blocked() {
    let mut devices = world();
    devices.befriend(PHONE, MAC);
    let mac = devices.at(PHONE).contacts()[0].clone();
    devices.at(PHONE).block(&mac).unwrap();
    devices.settle();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    assert!(devices.at(PHONE).scan_link_as_new(&offer.text).is_err());
    assert_eq!(devices.pending(PHONE), None);
}

#[test]
fn a_code_that_nobody_types_in_time_is_over_on_both_devices() {
    let mut devices = world();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);
    devices.at(PHONE).link_time_is_up();
    devices.settle();
    assert_eq!(devices.pending(PHONE), None);
    assert_eq!(devices.pending(MAC), None);
}

#[test]
fn a_new_device_that_restarts_after_the_code_was_typed_is_linked_still() {
    let mut devices = world();
    let offer = devices.at(MAC).offer_link_as_existing().unwrap();
    scan(&mut devices, &offer.text);
    let code = devices.shown_code(PHONE);
    devices.at(MAC).enter_link_code(&code).unwrap();
    devices.settle();
    devices.reopen_alone(PHONE);
    assert_eq!(devices.step(PHONE), Some(LinkStep::Finishing));
    let phone = devices.member(PHONE);
    devices.at(MAC).confirm_link(&phone).unwrap();
    devices.settle();
    assert_eq!(devices.linked(PHONE).len(), 2);
}
