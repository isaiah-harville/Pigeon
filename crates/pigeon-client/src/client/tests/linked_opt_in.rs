// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Hosts say that they show linked devices before the client reads them.

use super::devices::Devices;
use super::*;

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;

#[test]
fn an_app_that_does_not_show_linked_devices_sees_no_change_of_a_contact() {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
    for own in [PHONE, TABLET] {
        devices.at(own).read_linked_devices().unwrap();
    }
    devices.befriend(PHONE, BOB);
    devices.forget_events();
    let before = devices.at(BOB).contacts().to_vec();
    devices.link(PHONE, TABLET);
    assert_eq!(devices.at(BOB).contacts(), before);
    let heard = devices.events(BOB);
    assert!(
        !heard
            .iter()
            .any(|event| matches!(event, EventBody::Person(_)))
    );

    devices.at(BOB).send_text(&before[0], "still you?").unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(PHONE)), ["still you?"]);
}

#[test]
fn linking_waits_for_an_app_that_says_it_shows_linked_devices() {
    let mut devices = Devices::alone(&["Alice", "Alice"]);
    let refused = devices.at(1).offer_link().map(drop);
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    devices.at(1).read_linked_devices().unwrap();
    let offer = devices.at(1).offer_link().unwrap();
    let refused = devices.at(0).scan_link(&offer.text);
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
}

#[test]
fn an_app_that_showed_linked_devices_once_goes_on_hearing_of_removals() {
    let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
    devices.read_linked();
    devices.befriend(PHONE, BOB);
    devices.link(PHONE, TABLET);
    let alice = devices.at(BOB).resolve("alice").unwrap();
    devices.at(BOB).send_text(&alice, "both").unwrap();
    devices.settle();
    devices.reopen_alone(BOB);
    devices.reopen_alone(TABLET);
    devices.forget_events();

    let tablet = devices.member(TABLET);
    devices.at(PHONE).unlink_device(&tablet, &[]).unwrap();
    devices.settle();
    assert_eq!(devices.linked(TABLET), []);
    devices.at(BOB).send_text(&alice, "secret").unwrap();
    devices.settle();
    assert_eq!(texts(&devices.events(PHONE)), ["secret"]);
    assert!(texts(&devices.events(TABLET)).is_empty());
}

#[cfg(unix)]
#[test]
fn turning_linked_devices_on_fails_until_it_is_saved() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let mut alice = client(dir.path(), "Alice", "wss://relay.example/ws");
    let set_mode = |mode| {
        let folders = std::fs::read_dir(dir.path()).unwrap();
        let folders = folders.map(|entry| entry.unwrap().path());
        for folder in folders
            .filter(|path| path.is_dir())
            .chain([dir.path().to_path_buf()])
        {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    set_mode(0o500);
    assert!(alice.read_linked_devices().is_err());
    assert!(alice.offer_link().is_err());
    set_mode(0o700);
    alice.read_linked_devices().unwrap();
    drop(alice);
    assert!(reopen(dir.path()).offer_link().is_ok());
}
