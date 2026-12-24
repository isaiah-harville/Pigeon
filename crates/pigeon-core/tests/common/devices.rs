//! Clients that pass each other's envelopes, as relays would.

use std::collections::{BTreeMap, BTreeSet};

use pigeon_core::{
    ClientCommand, ClientOutput, Error, PersonId, PinnedDirectory, wire_proto as proto,
};
use prost::Message;
use proto::app_event::Body;

use super::chat::*;
use super::directory::*;
use super::{checkpoint, snapshot};

pub struct Devices {
    clients: BTreeMap<u8, Client>,
    mailboxes: BTreeMap<Vec<u8>, u8>,
    /// Devices whose relay takes nothing.
    pub unreachable: BTreeSet<u8>,
    steps: usize,
    pub refused: Vec<(u8, Error)>,
    events: Vec<(u8, Body)>,
}

impl Devices {
    /// One client for each seed, which is told the first account that names it.
    /// Every account's list, version 1, names all of its devices, and every
    /// client holds every list.
    pub fn of(accounts: &[(&str, &[u8])]) -> Self {
        let mut devices = Self {
            clients: BTreeMap::new(),
            mailboxes: BTreeMap::new(),
            unreachable: BTreeSet::new(),
            steps: 0,
            refused: Vec::new(),
            events: Vec::new(),
        };
        for (name, seeds) in accounts {
            for seed in *seeds {
                if !devices.clients.contains_key(seed) {
                    devices.join(*seed, name);
                }
            }
        }
        for (name, seeds) in accounts {
            let listed: Vec<_> = seeds.iter().map(|seed| (*seed, 1)).collect();
            devices.publish(&signed(name, 1, &listed));
        }
        devices
    }

    /// Clients launched from stored state, which know `pinned()`.
    pub fn stored(states: &[(u8, &[u8])]) -> Self {
        let mut devices = Self::of(&[]);
        devices.steps = 1_000_000;
        for (seed, state) in states {
            let state = proto::ClientCheckpoint::decode(*state).unwrap();
            let mut client = launched(state, *seed);
            client.pin_directory(pinned());
            devices.clients.insert(*seed, client);
            let mailbox = device(*seed, 1).card.mailbox_address().to_vec();
            devices.mailboxes.insert(mailbox, *seed);
        }
        devices
    }

    pub fn join(&mut self, seed: u8, name: &str) {
        let mut client = client(seed);
        client.pin_directory(pinned());
        self.clients.insert(seed, client);
        let mailbox = device(seed, 1).card.mailbox_address().to_vec();
        self.mailboxes.insert(mailbox, seed);
        self.run(seed, |id| ClientCommand::set_own_account(id, name))
            .unwrap();
    }

    /// A client of someone whom no directory lists.
    pub fn enter(&mut self, seed: u8, client: Client) {
        self.clients.insert(seed, client);
        let mailbox = device(seed, 1).card.mailbox_address().to_vec();
        self.mailboxes.insert(mailbox, seed);
    }

    /// What `from` has to deliver, and to whom, without delivering it.
    pub fn undelivered(&mut self, from: u8) -> Vec<(u8, proto::OutboundItem)> {
        let pending = snapshot(self.client(from)).pending_outbound;
        pending
            .into_iter()
            .filter_map(|item| Some((*self.mailboxes.get(&item.destination)?, item)))
            .collect()
    }

    pub fn seeds(&self) -> Vec<u8> {
        self.clients.keys().copied().collect()
    }

    pub fn client(&mut self, seed: u8) -> &mut Client {
        self.clients.get_mut(&seed).unwrap()
    }

    /// Restarts `seed`'s client from its saved state, with `directory` pinned.
    pub fn relaunch(&mut self, seed: u8, directory: Option<PinnedDirectory>) {
        let mut client = launched(checkpoint(self.client(seed)), seed);
        if let Some(directory) = directory {
            client.pin_directory(directory);
        }
        self.clients.insert(seed, client);
    }

    pub fn run(
        &mut self,
        seed: u8,
        command: impl FnOnce(String) -> Result<ClientCommand, Error>,
    ) -> Result<ClientOutput, Error> {
        self.steps += 1;
        let command = command(format!("step-{}", self.steps)).unwrap();
        self.client(seed).execute(command)
    }

    pub fn publish(&mut self, list: &[u8]) {
        for seed in self.clients.keys().copied().collect::<Vec<_>>() {
            self.give(seed, list).unwrap();
        }
    }

    pub fn give(&mut self, seed: u8, list: &[u8]) -> Result<ClientOutput, Error> {
        self.run(seed, |id| {
            ClientCommand::apply_device_list(id, list.to_vec(), None, 1)
        })
    }

    pub fn add(&mut self, seeds: &[u8], name: &str) {
        for seed in seeds {
            self.run(*seed, |id| ClientCommand::add_person(id, person(name)))
                .unwrap();
        }
    }

    pub fn send(
        &mut self,
        from: u8,
        to: &str,
        id: &str,
        text: &str,
    ) -> Result<ClientOutput, Error> {
        let body = message(text);
        let card = device(from, 1).card.encode();
        self.run(from, |step| {
            ClientCommand::send_to_person(step, person(to), application(id, body), vec![], card)
        })
    }

    /// Delivers and acknowledges everything until nothing is left to deliver
    /// to a device that can be reached.
    pub fn settle(&mut self) {
        while self.deliver(|_, _| true) {}
    }

    pub fn settle_between(&mut self, one: u8, other: u8) {
        while self.deliver(|from, to| [(one, other), (other, one)].contains(&(from, to))) {}
    }

    fn deliver(&mut self, may_pass: impl Fn(u8, u8) -> bool) -> bool {
        let mut any = false;
        for from in self.clients.keys().copied().collect::<Vec<_>>() {
            for item in snapshot(self.client(from)).pending_outbound {
                let to = self.mailboxes.get(&item.destination).copied();
                let Some(to) =
                    to.filter(|to| !self.unreachable.contains(to) && may_pass(from, *to))
                else {
                    continue;
                };
                any = true;
                self.steps += 1;
                let step = format!("step-{}", self.steps);
                if let Err(error) = apply(self.client(to), &step, &item.payload) {
                    self.refused.push((to, error));
                }
                self.run(from, |id| {
                    ClientCommand::acknowledge_effects(id, vec![item.item_id], vec![])
                })
                .unwrap();
            }
        }
        any
    }

    /// Takes every event `seed` has raised.
    pub fn events(&mut self, seed: u8) -> Vec<Body> {
        let pending = snapshot(self.client(seed)).pending_events;
        let ids = pending.iter().map(|event| event.event_id.clone()).collect();
        self.run(seed, |id| {
            ClientCommand::acknowledge_effects(id, vec![], ids)
        })
        .unwrap();
        pending.into_iter().filter_map(|event| event.body).collect()
    }

    /// The texts `seed` received, with the conversation each is in: empty for
    /// one the other person sent.
    pub fn texts(&mut self, seed: u8) -> Vec<(String, String)> {
        self.events(seed)
            .into_iter()
            .filter_map(|event| match event {
                Body::DirectApplicationReceived(received) => match received.application?.body? {
                    proto::direct_application::Body::Message(message) => {
                        Some((received.conversation_id, message.text))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    pub fn state_of(&mut self, seed: u8, device: u8) -> proto::PairwiseContactState {
        contact(self.client(seed), member(device))
    }
}

pub fn person(name: &str) -> PersonId {
    account(name).person_id()
}

pub fn person_hex(name: &str) -> String {
    let PersonId::Account(id) = person(name) else {
        unreachable!("an account names a person")
    };
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn message(text: &str) -> proto::direct_application::Body {
    proto::direct_application::Body::Message(proto::DirectMessage {
        text: text.into(),
        sender_timestamp_ms: 1,
        ..Default::default()
    })
}

pub fn application(id: &str, body: proto::direct_application::Body) -> proto::DirectApplication {
    proto::DirectApplication {
        application_id: id.into(),
        body: Some(body),
    }
}

/// What `texts` gives for messages the other person sent.
pub fn from_them(texts: &[&str]) -> Vec<(String, String)> {
    texts
        .iter()
        .map(|text| (String::new(), (*text).to_owned()))
        .collect()
}

pub fn changes(events: &[Body]) -> Vec<proto::PersonDevicesChanged> {
    events
        .iter()
        .filter_map(|event| match event {
            Body::PersonDevicesChanged(change) => Some(change.clone()),
            _ => None,
        })
        .collect()
}

/// Device `sender` sends Bob one text for each number, named after it.
pub fn send_numbered(devices: &mut Devices, sender: u8, range: std::ops::Range<usize>) {
    for n in range {
        let id = format!("m{n}");
        devices.send(sender, "bob", &id, &id).unwrap();
        devices.settle();
    }
}
