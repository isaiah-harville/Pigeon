//! Clients that share groups through one relay: it orders the commits, keeps
//! each group's log and Welcome drops, and checks nothing.

use std::collections::BTreeMap;

use pigeon_core::{
    ClientCommand, ClientOutput, CoordinatorReceipt, Error, GroupId, PersonId, wire_proto as proto,
};
use prost::Message;
use proto::OutboundKind as Kind;
use proto::app_event::Body;

use super::chat::*;
use super::devices::*;
use super::{TestIdentity, coordinator_candidate, receipt_hash, snapshot};

#[derive(Clone)]
enum Entry {
    Message { from: u8, payload: Vec<u8> },
    Commit(Vec<u8>),
}

#[derive(Default)]
struct Log {
    entries: Vec<Entry>,
    sequence: u64,
    head: [u8; 32],
}

pub struct Groups {
    pub devices: Devices,
    logs: BTreeMap<Vec<u8>, Log>,
    drops: BTreeMap<Vec<u8>, Vec<u8>>,
    read: BTreeMap<(u8, Vec<u8>), usize>,
    /// Devices that neither send to the group relay nor read it.
    pub offline: Vec<u8>,
    /// Devices whose commits the coordinator does not get yet.
    pub slow: Vec<u8>,
    /// Changes the commits the coordinator orders, as a modified client could.
    pub tamper: Option<fn(&mut proto::GroupMutationCandidate)>,
    pub registrations: Vec<proto::GroupRelayRegistration>,
    pub controls: Vec<proto::GroupRelayControl>,
}

impl Groups {
    pub fn of(accounts: &[(&str, &[u8])]) -> Self {
        Self::with(Devices::of(accounts))
    }

    pub fn with(devices: Devices) -> Self {
        Self {
            devices,
            logs: BTreeMap::new(),
            drops: BTreeMap::new(),
            read: BTreeMap::new(),
            offline: Vec::new(),
            slow: Vec::new(),
            tamper: None,
            registrations: Vec::new(),
            controls: Vec::new(),
        }
    }

    /// The group relay's place in a group whose log every stored client has read.
    pub fn resume(&mut self, coordination_id: &[u8], sequence: u64, head: [u8; 32]) {
        let log = Log {
            entries: Vec::new(),
            sequence,
            head,
        };
        self.logs.insert(coordination_id.to_vec(), log);
    }

    /// The last sequence and receipt hash of the log `resume` goes on with.
    pub fn place(&self, coordination_id: &[u8]) -> (u64, [u8; 32]) {
        let log = &self.logs[coordination_id];
        (log.sequence, log.head)
    }

    /// The relay deletes a mailbox whose time is up.
    pub fn expire(&mut self, coordination_id: &[u8]) {
        self.logs.remove(coordination_id);
    }

    pub fn lose_welcomes(&mut self) {
        self.drops.clear();
    }

    pub fn swap_last(&mut self, coordination_id: &[u8]) {
        let entries = &mut self.logs.get_mut(coordination_id).unwrap().entries;
        let last = entries.len() - 1;
        entries.swap(last - 1, last);
    }

    /// Every device of one person gets a chat with every device of the other.
    pub fn meet(&mut self, one: (&str, &[u8]), other: (&str, &[u8])) {
        self.devices.add(one.1, other.0);
        self.devices.add(other.1, one.0);
        for ((name, seeds), (to, _)) in [(one, other), (other, one)] {
            for seed in seeds {
                let id = format!("meet-{name}-{to}-{seed}");
                self.devices.send(*seed, to, &id, "hello").unwrap();
                self.settle();
            }
        }
        for seed in self.devices.seeds() {
            self.devices.events(seed);
        }
    }

    pub fn create(&mut self, owner: u8, members: &[u8]) -> GroupId {
        let coordinator = TestIdentity::new(super::COORDINATOR).root_public();
        let members = members.iter().map(|seed| root(*seed)).collect();
        self.devices
            .run(owner, |id| {
                ClientCommand::create_group(id, "Walkers", members, RELAY, coordinator)
            })
            .unwrap();
        self.settle();
        let groups = snapshot(self.devices.client(owner)).groups;
        GroupId::from_bytes(groups.last().unwrap().group_id.clone().try_into().unwrap())
    }

    pub fn say(&mut self, from: u8, group: GroupId, text: &str) -> Result<ClientOutput, Error> {
        self.devices.run(from, |id| {
            ClientCommand::send_group_text(id, group, text.as_bytes().to_vec(), "")
        })
    }

    /// Syncs, on each device, every person who needs it, until none does.
    pub fn sync(&mut self, now_ms: i64) {
        for _ in 0..8 {
            for seed in self.devices.seeds() {
                self.sync_on(seed, now_ms);
            }
            self.settle();
        }
    }

    pub fn sync_on(&mut self, seed: u8, now_ms: i64) {
        for group in snapshot(self.devices.client(seed)).groups {
            let id = GroupId::from_bytes(group.group_id.try_into().unwrap());
            for person in group.persons.iter().filter(|person| person.needs_sync) {
                self.sync_person(seed, id, &person.person_id, now_ms);
            }
        }
    }

    pub fn sync_person(&mut self, seed: u8, group: GroupId, person: &[u8], now_ms: i64) {
        let person = PersonId::from_bytes(person).unwrap();
        self.devices
            .run(seed, |id| {
                ClientCommand::sync_group_devices(id, group, person, now_ms, vec![])
            })
            .unwrap();
    }

    pub fn settle(&mut self) {
        loop {
            self.devices.settle();
            let sent = self.send();
            let read = self.read_logs();
            if !sent && !read {
                return;
            }
        }
    }

    fn send(&mut self) -> bool {
        let mut any = false;
        for seed in self.devices.seeds() {
            if self.offline.contains(&seed) {
                continue;
            }
            for item in snapshot(self.devices.client(seed)).pending_outbound {
                any |= self.take(seed, item);
            }
        }
        any
    }

    fn take(&mut self, from: u8, item: proto::OutboundItem) -> bool {
        match item.kind() {
            Kind::GroupMessage => {
                let payload = item.payload.clone();
                let log = self.logs.entry(item.destination.clone()).or_default();
                log.entries.push(Entry::Message { from, payload });
            }
            Kind::GroupRelayRegistration if self.slow.contains(&from) => return false,
            Kind::GroupCoordinator => {
                if self.slow.contains(&from) {
                    return false;
                }
                let mut submission =
                    proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).unwrap();
                if let Some(tamper) = self.tamper
                    && !submission.candidate.is_empty()
                {
                    let mut candidate =
                        proto::GroupMutationCandidate::decode(submission.candidate.as_slice())
                            .unwrap();
                    tamper(&mut candidate);
                    submission.candidate = candidate.encode_to_vec();
                }
                if !submission.candidate.is_empty() {
                    self.order(&item.destination, &submission);
                }
            }
            Kind::GroupWelcomeDrop => {
                let drop = proto::GroupWelcomeDrop::decode(item.payload.as_slice()).unwrap();
                self.drops.insert(drop.locator, drop.welcome);
            }
            Kind::GroupWelcomeFetch => {
                let Some(welcome) = self.drops.get(&item.destination).cloned() else {
                    return false;
                };
                let joined = self.devices.run(from, |id| {
                    ClientCommand::apply_group_welcome_drop(id, welcome)
                });
                let Err(error) = joined else {
                    return true;
                };
                self.devices.refused.push((from, error));
            }
            Kind::GroupRelayRegistration => {
                let registration =
                    proto::GroupRelayRegistration::decode(item.payload.as_slice()).unwrap();
                self.registrations.push(registration);
            }
            Kind::GroupRelayControl => {
                let control = proto::GroupRelayControl::decode(item.payload.as_slice()).unwrap();
                self.controls.push(control);
            }
            _ => return false,
        }
        self.devices
            .run(from, |id| {
                ClientCommand::acknowledge_effects(id, vec![item.item_id], vec![])
            })
            .unwrap();
        true
    }

    fn order(&mut self, coordination_id: &[u8], submission: &proto::GroupCoordinatorSubmission) {
        let log = self.logs.entry(coordination_id.to_vec()).or_default();
        log.sequence += 1;
        let id = coordination_id.try_into().unwrap();
        let candidate = coordinator_candidate(submission, log.sequence, log.head, id);
        log.head = receipt_hash(&candidate);
        log.entries.push(Entry::Commit(candidate));
    }

    fn read_logs(&mut self) -> bool {
        let mut any = false;
        for seed in self.devices.seeds() {
            if self.offline.contains(&seed) {
                continue;
            }
            while self.read_next(seed) {
                any = true;
            }
        }
        any
    }

    /// Reads the next message of a mailbox that a group left.
    fn read_former(&mut self, seed: u8) -> bool {
        for group in snapshot(self.devices.client(seed)).groups {
            for former in group.former_mailboxes {
                let key = (seed, former.coordination_id.clone());
                let at = self.read.get(&key).copied().unwrap_or_default();
                let log = self.logs.get(&former.coordination_id);
                let Some(entry) = log.and_then(|log| log.entries.get(at).cloned()) else {
                    continue;
                };
                self.read.insert(key, at + 1);
                if let Entry::Message { from, payload } = entry
                    && from != seed
                {
                    let read = |id: String| {
                        let command = proto::ClientCommand {
                            version: pigeon_core::PROTOCOL_VERSION,
                            command_id: id.clone(),
                            body: Some(proto::client_command::Body::ApplyInbound(
                                proto::ApplyInbound {
                                    kind: proto::OutboundKind::GroupMessage as i32,
                                    payload,
                                    request_id: id,
                                    now_ms: 0,
                                    former_mailbox: former.coordination_id.clone(),
                                },
                            )),
                        };
                        ClientCommand::decode(&command.encode_to_vec())
                    };
                    if let Err(error) = self.devices.run(seed, read) {
                        self.devices.refused.push((seed, error));
                    }
                }
                return true;
            }
        }
        false
    }

    fn read_next(&mut self, seed: u8) -> bool {
        if self.read_former(seed) {
            return true;
        }
        let local = root(seed).to_vec();
        for group in snapshot(self.devices.client(seed)).groups {
            let coordination_id = group.coordination_id.clone();
            if !group.member_identities.contains(&local) || group.dissolved {
                continue;
            }
            let key = (seed, coordination_id.clone());
            let at = self.read.get(&key).copied().unwrap_or_default();
            let Some(entry) = self
                .logs
                .get(&coordination_id)
                .and_then(|log| log.entries.get(at).cloned())
            else {
                continue;
            };
            let result = match entry {
                Entry::Message { from, .. } if from == seed => Ok(()),
                Entry::Message { payload, .. } => self
                    .devices
                    .run(seed, |id| ClientCommand::apply_group_message(id, payload))
                    .map(drop),
                Entry::Commit(candidate) => {
                    let (receipt, _) = CoordinatorReceipt::decode_candidate(&candidate).unwrap();
                    if receipt.sequence <= group.coordinator_sequence {
                        self.read.insert(key, at + 1);
                        return true;
                    }
                    let id = format!("commit-{seed}-{}", hex(&receipt_hash(&candidate)));
                    let command =
                        ClientCommand::apply_group_coordinator_candidate(id, candidate).unwrap();
                    self.devices.client(seed).execute(command).map(drop)
                }
            };
            let after = self.group(seed, group_id(&group.group_id)).unwrap();
            if after.held_commit.is_some()
                && (matches!(result, Err(Error::GroupHeld))
                    || after.coordinator_sequence == group.coordinator_sequence)
            {
                continue;
            }
            if let Err(error) = result {
                self.devices.refused.push((seed, error));
            }
            self.read.insert(key, at + 1);
            let capability = after.capability_id.clone();
            let _ = self.devices.run(seed, |id| {
                ClientCommand::confirm_group_relay_authorization(
                    id,
                    group_id(&group.group_id),
                    capability.try_into().unwrap_or_default(),
                )
            });
            return true;
        }
        false
    }

    pub fn group(&mut self, seed: u8, group: GroupId) -> Option<proto::GroupState> {
        snapshot(self.devices.client(seed))
            .groups
            .into_iter()
            .find(|state| state.group_id == group.as_bytes())
    }

    /// The devices `seed` believes are in the group, by seed.
    pub fn members(&mut self, seed: u8, group: GroupId) -> Vec<u8> {
        let members = self.group(seed, group).unwrap().member_identities;
        self.devices
            .seeds()
            .into_iter()
            .filter(|other| members.contains(&root(*other).to_vec()))
            .collect()
    }

    pub fn person(&mut self, seed: u8, group: GroupId, name: &str) -> proto::GroupPersonState {
        let id = person(name).to_bytes();
        let persons = self.group(seed, group).unwrap().persons;
        persons
            .into_iter()
            .find(|state| state.person_id == id)
            .unwrap()
    }

    /// The device changes `seed` has heard of in groups: the kind, the device's
    /// seed, and whether it left.
    pub fn device_notices(&mut self, seed: u8) -> Vec<(proto::GroupPolicyChangeKind, u8, bool)> {
        let seeds = self.devices.seeds();
        let device = |identity: &[u8]| {
            let is_it = |seed: &&u8| root(**seed).as_slice() == identity;
            seeds.iter().find(is_it).copied().unwrap_or_default()
        };
        self.devices
            .events(seed)
            .into_iter()
            .filter_map(|event| match event {
                Body::GroupPolicyChanged(change) if !change.person_id.is_empty() => {
                    let kind = change.kind();
                    Some((
                        kind,
                        device(&change.subject_identity),
                        change.subject_removed,
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// The group texts `seed` has had, and who each is shown as from.
    pub fn group_texts(&mut self, seed: u8) -> Vec<(Vec<u8>, String)> {
        self.devices
            .events(seed)
            .into_iter()
            .filter_map(|event| match event {
                Body::GroupMessageReceived(text) => {
                    Some((text.sender_person_id, String::from_utf8(text.body).unwrap()))
                }
                _ => None,
            })
            .collect()
    }
}

fn group_id(bytes: &[u8]) -> GroupId {
    GroupId::from_bytes(bytes.try_into().unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn root(seed: u8) -> pigeon_core::SigningPublicKey {
    TestIdentity::new(seed).root_public()
}

pub fn from(name: &str, text: &str) -> (Vec<u8>, String) {
    (person(name).to_bytes(), text.to_owned())
}
