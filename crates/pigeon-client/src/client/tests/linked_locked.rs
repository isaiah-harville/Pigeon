// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A device that locks while it is linking still opens and still gets messages.

use std::sync::Arc;
use std::time::Instant;

use super::devices::Devices;
use super::host_keys::{DeviceKeys, hosted, try_open};
use super::*;
use crate::client::HeldNote;

const PHONE: usize = 0;
const BOB: usize = 1;
const TABLET: usize = 2;

/// Alice's phone, whose keys the host holds, Bob, whom she knows, and her new
/// tablet.
struct World {
    devices: Devices,
    keys: Arc<DeviceKeys>,
    phone_dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let mut devices = Devices::alone(&["Alice", "Bob", "Alice"]);
        let phone_dir = tempfile::tempdir().unwrap();
        let keys = DeviceKeys::new(9);
        drop(devices.take(PHONE));
        devices.put(PHONE, hosted(phone_dir.path(), &keys, "Alice 0"));
        devices.read_linked();
        devices.befriend(PHONE, BOB);
        devices.forget_events();
        Self {
            devices,
            keys,
            phone_dir,
        }
    }

    /// The phone locks, and Bob writes to it.
    fn bob_writes_while_locked(&mut self) {
        self.keys.lock(true);
        let alice = self.devices.at(BOB).contacts()[0].clone();
        self.devices.at(BOB).send_text(&alice, "hi").unwrap();
        for deposit in self.devices.at(BOB).pending_deposits().unwrap() {
            self.devices.at(PHONE).receive(&decode(&deposit));
        }
    }

    /// Carries notes until one is on the phone, which locks before its host
    /// looks for events.
    fn lock_when_a_note_waits(&mut self) {
        for _ in 0..5 {
            self.keys.lock(false);
            drain(self.devices.at(PHONE));
            for (from, to) in [(PHONE, TABLET), (TABLET, PHONE)] {
                for deposit in self.devices.at(from).pending_deposits().unwrap() {
                    self.devices.at(to).receive(&decode(&deposit));
                    self.devices.at(from).deposit_confirmed(&deposit.item_id);
                }
                drain(self.devices.at(TABLET));
            }
            self.keys.lock(true);
            drain(self.devices.at(PHONE));
            if self.devices.at(PHONE).held_link_note == HeldNote::NeedsKeys {
                return;
            }
        }
        panic!("no note arrived");
    }

    fn phone_hears(&mut self, text: &str) {
        let event = self.devices.at(PHONE).next_event().unwrap().unwrap();
        assert!(matches!(event.body, EventBody::Message { text: heard, .. } if heard == text));
    }
}

#[test]
fn a_link_whose_time_is_up_while_locked_stops_no_message_and_no_start() {
    let mut world = World::new();
    world.devices.scan(PHONE, TABLET);
    drain(world.devices.at(PHONE));
    world.keys.lock(true);
    world.devices.at(PHONE).link_time_is_up();
    assert_eq!(world.devices.at(PHONE).next_event().unwrap(), None);
    assert_eq!(world.devices.pending(PHONE), None);
    world.bob_writes_while_locked();
    world.phone_hears("hi");

    drop(world.devices.take(PHONE));
    let phone = try_open(world.phone_dir.path(), world.keys.clone()).unwrap();
    world.devices.put(PHONE, phone);
    world.phone_hears("hi");
    world.keys.lock(false);
    world.devices.settle();
    assert_eq!(world.devices.pending(PHONE), None);
}

#[test]
fn a_linking_note_that_needs_locked_keys_waits_and_holds_no_message_back() {
    let mut world = World::new();
    let offer = world.devices.at(TABLET).offer_link().unwrap();
    world.devices.at(PHONE).scan_link(&offer.text).unwrap();
    world.lock_when_a_note_waits();
    world.bob_writes_while_locked();
    world.phone_hears("hi");

    let wakes_host = |world: &mut World| {
        let synced = world.devices.at(PHONE).sync_group_devices(Instant::now());
        synced.unwrap().took_step
    };
    assert!(!wakes_host(&mut world));
    world.keys.lock(false);
    world.devices.at(PHONE).keys_available().unwrap();
    assert!(wakes_host(&mut world));
    assert!(!wakes_host(&mut world));
    world.devices.settle();
    world.devices.shown_code(PHONE);
}

#[test]
fn a_phone_that_locks_right_after_linking_tells_the_tablet_of_contacts_later() {
    let mut world = World::new();
    world.devices.agree(PHONE, TABLET);
    let tablet = world.devices.member(TABLET);
    world.devices.at(PHONE).confirm_link(&tablet).unwrap();
    world.keys.lock(true);
    drain(world.devices.at(PHONE));
    world.bob_writes_while_locked();
    world.phone_hears("hi");
    assert!(world.devices.at(TABLET).contacts().is_empty());

    world.keys.lock(false);
    world.devices.settle();
    assert_eq!(world.devices.at(TABLET).contacts().len(), 1);
}
