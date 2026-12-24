// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Groups of people with several devices, and the group relay between them.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use pigeon_core::{SigningKeypair, SigningPublicKey};

use super::coordinator::{Coordinator, GROUP_RELAY};
use super::devices::Devices;
use super::*;
use crate::client::group_devices::Members;
use crate::event::MemberRef;
use crate::group_relay::wire::Receipt;
use crate::route::{Action, route};

/// A device in a group of devices.
pub(super) fn member_ref(member_id: String) -> MemberRef {
    MemberRef {
        member_id,
        person_id: None,
        is_me: false,
    }
}

/// How a client with no account reads its events.
pub(super) fn device(me: SigningPublicKey) -> Members {
    Members {
        me,
        own_person: None,
        linked: Vec::new(),
    }
}

pub(super) struct GroupWorld {
    pub(super) devices: Devices,
    pub(super) coordinator: Coordinator,
    commits: Vec<(Receipt, Vec<u8>)>,
    entries: Vec<(usize, Vec<u8>)>,
    /// Each Welcome with how many entries the log had by then.
    drops: HashMap<[u8; 32], (Vec<u8>, usize)>,
    /// How much of `commits` and `entries` each device read.
    read: Vec<(usize, usize)>,
    /// Devices whose connection to the group relay is down.
    pub(super) offline: HashSet<usize>,
    /// Devices that are switched off.
    pub(super) off: HashSet<usize>,
    pub(super) now: Instant,
}

impl GroupWorld {
    /// Each device is signed in, and everyone's devices know everyone else.
    pub(super) fn of(names: &[&str]) -> Self {
        let mut world = Self::around(Devices::of(names));
        for from in 0..names.len() {
            for to in names.iter().filter(|to| **to != names[from]) {
                let to = super::devices::person(to);
                world.devices.at(from).add_person(&to).unwrap();
                world.devices.at(from).send_text(&to, "hi").unwrap();
            }
        }
        world.devices.settle();
        world.devices.forget_events();
        world
    }

    pub(super) fn around(devices: Devices) -> Self {
        Self {
            read: vec![(0, 0); devices.len()],
            devices,
            coordinator: Coordinator {
                key: SigningKeypair::from_seed(&[0x61; 32]),
                coordination_id: [0; 32],
                sequence: 0,
                head: [0; 32],
            },
            commits: Vec::new(),
            entries: Vec::new(),
            drops: HashMap::new(),
            offline: HashSet::new(),
            off: HashSet::new(),
            now: Instant::now(),
        }
    }

    /// `founder` makes a group with the people of `invited`, by one device of
    /// theirs each, and everyone's other devices join.
    pub(super) fn found(&mut self, founder: usize, invited: &[usize]) -> String {
        let ids: Vec<_> = invited
            .iter()
            .map(|index| self.devices.id(*index))
            .collect();
        let key = self.coordinator.key.public_key();
        let client = self.devices.at(founder);
        let contacts: Vec<_> = ids.iter().map(|id| client.resolve(id).unwrap()).collect();
        client
            .create_group("Birds", &contacts, GROUP_RELAY, key)
            .unwrap();
        self.settle();
        let group = self.devices.at(founder).groups().unwrap().remove(0);
        group.group_id
    }

    /// Connects the device last added to `devices`.
    pub(super) fn add_device(&mut self) {
        self.read.push((0, 0));
    }

    pub(super) fn group(&mut self, device: usize) -> Option<Group> {
        self.devices.at(device).groups().unwrap().pop()
    }

    /// The devices in the group, as `device` sees it, by index.
    pub(super) fn members(&mut self, device: usize) -> Vec<usize> {
        let members = self.group(device).map(|group| group.members);
        let members = members.unwrap_or_default();
        (0..self.devices.len())
            .filter(|index| members.contains(&self.devices.id(*index)))
            .collect()
    }

    /// Lets everyone do all they have to do, however long they would wait.
    pub(super) fn settle(&mut self) {
        let mut quiet = 0;
        for _ in 0..60 {
            self.now += Duration::from_secs(11 * 60);
            quiet = if self.step() { 0 } else { quiet + 1 };
            if quiet == 3 {
                return;
            }
        }
        panic!("the group did not settle");
    }

    /// One round of every device's connections. Returns whether anything moved.
    pub(super) fn step(&mut self) -> bool {
        let mut moved = false;
        for index in 0..self.devices.len() {
            if self.offline.contains(&index) || self.off.contains(&index) {
                continue;
            }
            let now = self.now;
            self.devices.at(index).sync_group_devices(now).unwrap();
            moved |= self.send(index);
            moved |= self.receive(index);
        }
        let on: Vec<_> = (0..self.devices.len())
            .filter(|index| !self.off.contains(index))
            .collect();
        self.devices.settle_among(&on);
        moved
    }

    fn send(&mut self, index: usize) -> bool {
        let mut moved = false;
        let (_, fetches) = self.devices.at(index).group_relay_work().unwrap();
        for fetch in fetches {
            let dropped = self.drops.get(&fetch.locator).cloned();
            let (welcome, entries) = dropped.unzip();
            let client = self.devices.at(index);
            client.settle_welcome_fetch(&fetch.item_id, welcome);
            let group = client.snapshot().unwrap().groups.pop();
            let commits = group.map_or(0, |group| group.coordinator_sequence);
            self.read[index] = (commits as usize, entries.unwrap_or_default());
            moved = true;
        }
        let pending = self.devices.at(index).snapshot().unwrap().pending_outbound;
        for item in pending {
            match route(&item) {
                Ok(Action::GroupAppend { ciphertext, .. }) => {
                    self.entries.push((index, ciphertext))
                }
                Ok(Action::GroupRegistration { registration, .. }) => {
                    self.coordinator.coordination_id =
                        registration.coordination_id.try_into().unwrap();
                }
                Ok(Action::GroupControl(_)) => {}
                Ok(Action::WelcomeDeposit {
                    locator, welcome, ..
                }) => {
                    self.drops.insert(locator, (welcome, self.entries.len()));
                }
                Ok(Action::CoordinatorSubmit {
                    claimed_base_epoch,
                    candidate,
                    ..
                }) => {
                    let receipt = self.coordinator.order(&proto::GroupCoordinatorSubmission {
                        claimed_base_epoch,
                        candidate: candidate.clone(),
                        ..Default::default()
                    });
                    self.commits.push((receipt, candidate));
                }
                _ => continue,
            }
            self.devices
                .at(index)
                .forget_outbound(&item.item_id)
                .unwrap();
            moved = true;
        }
        moved
    }

    fn receive(&mut self, index: usize) -> bool {
        let groups = self.devices.at(index).group_relay_work().unwrap().0.groups;
        let Some(group) = groups.last() else {
            return false;
        };
        let coordination_id = self.coordinator.coordination_id;
        assert_eq!(group.coordination_id, coordination_id);
        if let Ok(capability) = group.capability_id.as_slice().try_into() {
            let group_id = group.group_id.as_slice().try_into().unwrap();
            let client = self.devices.at(index);
            let _ = client.confirm_group_relay_authorization(group_id, capability);
        }
        let before = self.read[index];
        while self.read[index].0 < self.commits.len() {
            let (receipt, candidate) = self.commits[self.read[index].0].clone();
            let label = format!("commit-{}", receipt.sequence);
            let client = self.devices.at(index);
            if client
                .apply_coordinator_candidate(&receipt, candidate, &label)
                .is_err()
            {
                return self.read[index] != before;
            }
            self.read[index].0 += 1;
        }
        while self.read[index].1 < self.entries.len() {
            let at = self.read[index].1;
            let (from, entry) = self.entries[at].clone();
            if from != index {
                let client = self.devices.at(index);
                let read = client.apply_group_entry(&coordination_id, false, at as u64, entry);
                if read == Disposition::Retry {
                    break;
                }
            }
            self.read[index].1 += 1;
        }
        self.read[index] != before
    }
}
