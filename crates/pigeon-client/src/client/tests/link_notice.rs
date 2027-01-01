// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How a new device hears that it was linked. The user may lock the phone that
//! linked it a moment later.

use super::devices::Devices;
use super::*;
use crate::client::LinkStep;

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;

/// Alice's phone, which has just linked her tablet and sent nothing since.
fn just_linked() -> Devices {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.agree(PHONE, TABLET);
    let tablet = devices.member(TABLET);
    devices.at(PHONE).confirm_link(&tablet).unwrap();
    devices
}

fn to_tablet(devices: &mut Devices) -> Vec<Deposit> {
    let tablet = devices.at(TABLET).mailbox_address();
    let mut deposits = devices.at(PHONE).pending_deposits().unwrap();
    deposits.retain(|deposit| deposit.recipient == tablet);
    deposits
}

#[test]
fn only_the_notice_of_a_link_skips_the_wait_of_copies_for_own_devices() {
    let mut devices = just_linked();
    let notice = to_tablet(&mut devices);
    assert!(!notice.is_empty());
    for deposit in &notice {
        assert!(deposit.at_once && deposit.to_own_device);
    }
    let bob = devices.at(PHONE).resolve("bob").unwrap();
    devices.at(PHONE).send_text(&bob, "hello").unwrap();
    let later = to_tablet(&mut devices).split_off(notice.len());
    assert!(!later.is_empty());
    assert!(later.iter().all(|deposit| !deposit.at_once));
}

#[test]
fn the_phone_goes_on_linking_until_a_relay_has_the_notice() {
    let mut devices = just_linked();
    let tablet = devices.member(TABLET);
    let pending = devices.pending(PHONE).unwrap();
    assert_eq!(pending.step, LinkStep::Finishing);
    assert_eq!(pending.device, Some(tablet));

    for deposit in to_tablet(&mut devices) {
        devices.at(TABLET).receive(&decode(&deposit));
        devices.at(PHONE).deposit_confirmed(&deposit.item_id);
    }
    assert_eq!(devices.pending(PHONE), None);
    drain(devices.at(TABLET));
    assert!(devices.linked(TABLET).contains(&tablet));
    assert_eq!(devices.pending(TABLET), None);
}

#[test]
fn leaving_the_screen_early_keeps_the_device_linked() {
    let mut devices = just_linked();
    let tablet = devices.member(TABLET);
    devices.at(PHONE).cancel_link().unwrap();
    assert!(devices.linked(PHONE).contains(&tablet));
    devices.settle();
    assert!(devices.linked(TABLET).contains(&tablet));
}

#[test]
fn a_device_that_cannot_be_told_keeps_nobody_from_linking_another() {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice", "Alice"]);
    devices.read_linked();
    devices.agree(PHONE, TABLET);
    let tablet = devices.member(TABLET);
    devices.at(PHONE).confirm_link(&tablet).unwrap();
    devices.at(PHONE).cancel_link().unwrap();
    assert_eq!(devices.pending(PHONE), None);

    devices.at(PHONE).offer_link_as_existing().unwrap();
    devices.at(PHONE).cancel_link().unwrap();
    assert_eq!(devices.pending(PHONE), None, "the tablet is not this link");
    let notice = to_tablet(&mut devices);
    assert!(!notice.is_empty() && notice.iter().all(|deposit| deposit.at_once));
}

#[test]
fn the_new_device_is_told_before_contacts_who_were_there_first() {
    let mut devices = just_linked();
    let tablet = devices.at(TABLET).mailbox_address();
    let deposits = devices.at(PHONE).pending_deposits().unwrap();
    let told: Vec<_> = deposits
        .iter()
        .filter(|deposit| deposit.item_id.contains(":links:"))
        .map(|deposit| deposit.recipient)
        .collect();
    assert_eq!(told.len(), 2);
    assert_eq!(told[0], tablet);
}

#[test]
fn a_host_goes_on_running_only_for_its_users_own_devices() {
    let mut devices = just_linked();
    assert!(devices.at(PHONE).has_copies_to_send().unwrap());
    for deposit in to_tablet(&mut devices) {
        devices.at(PHONE).deposit_confirmed(&deposit.item_id);
    }
    assert!(!devices.at(PHONE).pending_deposits().unwrap().is_empty());
    assert!(!devices.at(PHONE).has_copies_to_send().unwrap());
}

#[test]
fn removing_the_new_device_ends_the_wait_for_its_notice() {
    let mut devices = just_linked();
    let tablet = devices.member(TABLET);
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    assert_eq!(devices.pending(PHONE), None);
}
