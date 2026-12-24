// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! People with several devices, each a client of its own, and the relays
//! between them.

use std::collections::HashSet;

use pigeon_core::{
    AccountName, ContactCard, DeviceList, ListedDevice, PersonId, PinnedDirectory, SigningKeypair,
};

use super::*;

pub(super) const DIRECTORY: &str = "Example Accounts";
const RELAY: &str = "wss://relay.example/ws";

pub(super) fn directory_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[200; 32])
}

pub(super) fn account(name: &str) -> AccountName {
    AccountName::new(DIRECTORY, name).unwrap()
}

pub(crate) fn person(name: &str) -> PersonId {
    account(name).person_id()
}

pub(super) fn conversation(name: &str) -> String {
    crate::directory::conversation_id(&person(name))
}

pub(super) fn pin(client: &mut Client) {
    let key = directory_key().public_key();
    client.pin_directory(PinnedDirectory::new(DIRECTORY, vec![key]).unwrap());
}

/// The key the directory goes over to, which `pin` leaves out.
pub(super) fn next_key() -> SigningKeypair {
    SigningKeypair::from_seed(&[201; 32])
}

pub(super) fn pin_both(client: &mut Client) {
    let keys = vec![directory_key().public_key(), next_key().public_key()];
    client.pin_directory(PinnedDirectory::new(DIRECTORY, keys).unwrap());
}

/// The same list, signed by the directory's next key.
pub(super) fn resigned(list: &[u8]) -> Vec<u8> {
    let pinned = PinnedDirectory::new(DIRECTORY, vec![directory_key().public_key()]).unwrap();
    let list = pinned.verify(list).unwrap().list().clone();
    list.sign(&next_key()).encode()
}

pub(super) fn hex_id(client: &Client) -> String {
    hex::encode(client.member_id().as_bytes())
}

/// What the directory hands out for `name`: each device with the list version
/// that first held it.
pub(super) fn listing(name: &str, version: u64, devices: &[(&Client, u64)]) -> Vec<u8> {
    let devices = devices
        .iter()
        .map(|(device, added_version)| ListedDevice {
            card: ContactCard::decode(&device.card().unwrap()).unwrap(),
            added_version: *added_version,
        })
        .collect();
    DeviceList::new(account(name), version, 1_700_000_000_000, devices)
        .unwrap()
        .sign(&directory_key())
        .encode()
}

pub(crate) struct Devices {
    dirs: Vec<tempfile::TempDir>,
    clients: Vec<Client>,
    names: Vec<String>,
    /// Devices whose relay takes nothing, by index.
    pub(super) unreachable: HashSet<usize>,
    events: Vec<Vec<EventBody>>,
}

impl Devices {
    /// One client for each name, signed in to that account. Clients with one
    /// name are one person's devices, the earlier ones listed first.
    pub(crate) fn of(names: &[&str]) -> Self {
        let mut devices = Self::unsigned(names);
        devices.sign_in();
        devices
    }

    /// The same clients before any of them has an account.
    pub(crate) fn unsigned(names: &[&str]) -> Self {
        let mut devices = Self {
            dirs: Vec::new(),
            clients: Vec::new(),
            names: Vec::new(),
            unreachable: HashSet::new(),
            events: Vec::new(),
        };
        for name in names {
            devices.open(name);
        }
        devices
    }

    /// Signs every client in and hands each the first list of every account.
    pub(crate) fn sign_in(&mut self) {
        for index in 0..self.clients.len() {
            self.clients[index].set_account(&self.names[index]).unwrap();
        }
        for name in self.names.iter().cloned().collect::<HashSet<_>>() {
            let list = self.list(&name, 1, |_| 1);
            self.publish(&list);
        }
    }

    /// Adds a client to the account without listing it.
    pub(super) fn join(&mut self, name: &str) -> usize {
        let index = self.open(name);
        self.clients[index].set_account(name).unwrap();
        index
    }

    /// Clients of an app with no directory.
    pub(super) fn alone(names: &[&str]) -> Self {
        let mut devices = Self::unsigned(&[]);
        for name in names {
            devices.open_alone(name);
        }
        devices
    }

    pub(super) fn open(&mut self, name: &str) -> usize {
        let index = self.open_alone(name);
        pin(&mut self.clients[index]);
        index
    }

    pub(super) fn open_alone(&mut self, name: &str) -> usize {
        let dir = tempfile::tempdir().unwrap();
        let index = self.clients.len();
        let client = client(dir.path(), &format!("{name} {index}"), RELAY);
        self.dirs.push(dir);
        self.clients.push(client);
        self.names.push(name.to_owned());
        self.events.push(Vec::new());
        index
    }

    /// Every client of the account, each first listed in `added(index)`.
    pub(super) fn list(&self, name: &str, version: u64, added: impl Fn(usize) -> u64) -> Vec<u8> {
        self.list_of(name, version, added, |_| true)
    }

    pub(super) fn list_of(
        &self,
        name: &str,
        version: u64,
        added: impl Fn(usize) -> u64,
        keep: impl Fn(usize) -> bool,
    ) -> Vec<u8> {
        let devices: Vec<_> = (0..self.clients.len())
            .filter(|index| self.names[*index] == name && keep(*index))
            .map(|index| (&self.clients[index], added(index)))
            .collect();
        listing(name, version, &devices)
    }

    pub(super) fn publish(&mut self, list: &[u8]) {
        for client in &mut self.clients {
            client.apply_device_list(list).unwrap();
        }
    }

    pub(super) fn len(&self) -> usize {
        self.clients.len()
    }

    pub(crate) fn at(&mut self, index: usize) -> &mut Client {
        &mut self.clients[index]
    }

    /// Takes one client out, for a test that drives it itself.
    pub(crate) fn take(&mut self, index: usize) -> Client {
        let spare = tempfile::tempdir().unwrap();
        let client = client(spare.path(), "spare", RELAY);
        std::mem::replace(&mut self.clients[index], client)
    }

    pub(super) fn put(&mut self, index: usize, client: Client) {
        self.clients[index] = client;
    }

    pub(super) fn reopen(&mut self, index: usize) {
        self.reopen_alone(index);
        pin(&mut self.clients[index]);
    }

    pub(super) fn reopen_alone(&mut self, index: usize) {
        drop(self.take(index));
        self.clients[index] = reopen(self.dirs[index].path());
    }

    /// The two swapped cards in person.
    pub(super) fn befriend(&mut self, one: usize, other: usize) {
        let cards = [one, other].map(|index| self.clients[index].card().unwrap());
        self.clients[one]
            .add_contact(&card::qr_payload(&cards[1]), true)
            .unwrap();
        self.clients[other]
            .add_contact(&card::qr_payload(&cards[0]), true)
            .unwrap();
        self.settle();
    }

    pub(super) fn id(&self, index: usize) -> String {
        hex_id(&self.clients[index])
    }

    /// Carries every deposit between these clients until none is left that can
    /// be delivered.
    pub(crate) fn settle(&mut self) {
        let all: Vec<_> = (0..self.clients.len()).collect();
        self.settle_among(&all);
    }

    pub(super) fn settle_among(&mut self, among: &[usize]) {
        let mailboxes: Vec<_> = self.clients.iter().map(Client::mailbox_address).collect();
        let mut quiet_rounds = 0;
        for _ in 0..30 {
            let mut moved = false;
            for from in among.iter().copied() {
                for deposit in self.clients[from].pending_deposits().unwrap() {
                    let to = mailboxes
                        .iter()
                        .position(|mailbox| *mailbox == deposit.recipient)
                        .filter(|to| among.contains(to) && !self.unreachable.contains(to));
                    let Some(to) = to else {
                        continue;
                    };
                    moved = true;
                    let received = self.clients[to].receive(&decode(&deposit));
                    assert_eq!(received.disposition(), Disposition::Consumed);
                    self.clients[from].deposit_confirmed(&deposit.item_id);
                }
                let events = drain(&mut self.clients[from]);
                moved |= !events.is_empty();
                self.events[from].extend(events);
            }
            quiet_rounds = if moved { 0 } else { quiet_rounds + 1 };
            if quiet_rounds == 2 {
                return;
            }
        }
        panic!("deliveries did not settle");
    }

    /// What `index` was handed since the last call.
    pub(super) fn events(&mut self, index: usize) -> Vec<EventBody> {
        std::mem::take(&mut self.events[index])
    }

    pub(super) fn forget_events(&mut self) {
        self.events.iter_mut().for_each(Vec::clear);
    }
}
