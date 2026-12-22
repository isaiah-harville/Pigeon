// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{HashMap, VecDeque};

use crate::durable::{GroupJournal, GroupRecord};
use crate::signing::{KeyDigest, PublicKey};

pub const GROUP_ID_BYTES: usize = 32;
pub const CAPABILITY_ID_BYTES: usize = 32;

mod delivery;
mod maintenance;
mod registration;
mod replaced;

use replaced::ReplacedCapability;
#[cfg(test)]
pub use replaced::REPLACED_GENERATIONS;

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub lease_secs: u64,
    pub max_groups: usize,
    pub max_capabilities_per_group: usize,
    pub max_entry_bytes: usize,
    pub max_entries_per_group: usize,
    /// Ciphertext one group may hold.
    pub max_group_bytes: usize,
    pub max_total_bytes: usize,
    pub max_fetch_batch_bytes: usize,
    /// How long a capability a replacement retired may still read the
    /// coordinator log.
    pub replaced_capability_ttl_secs: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilityRegistration {
    pub capability_id: [u8; CAPABILITY_ID_BYTES],
    pub public_key: PublicKey,
    pub can_append: bool,
    pub can_read: bool,
    pub can_control: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupRegistration {
    pub coordination_id: [u8; GROUP_ID_BYTES],
    pub authorization_generation: u64,
    pub permanent_controller_public_key: PublicKey,
    pub capabilities: Vec<CapabilityRegistration>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupCapability {
    pub coordination_id: [u8; GROUP_ID_BYTES],
    pub capability_id: [u8; CAPABILITY_ID_BYTES],
    pub public_key: PublicKey,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegisteredGroup {
    coordination_id: [u8; GROUP_ID_BYTES],
    capabilities: Vec<CapabilityRegistration>,
}

impl RegisteredGroup {
    #[cfg(test)]
    pub fn id(&self) -> &[u8; GROUP_ID_BYTES] {
        &self.coordination_id
    }

    #[cfg(test)]
    pub fn capability(&self, index: usize) -> GroupCapability {
        GroupCapability {
            coordination_id: self.coordination_id,
            capability_id: self.capabilities[index].capability_id,
            public_key: self.capabilities[index].public_key,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppendReceipt {
    pub sequence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupEntry {
    pub sequence: u64,
    pub ciphertext: Vec<u8>,
    pub timestamp: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreError {
    AlreadyRegistered,
    AtCapacity,
    CapabilityLimit,
    InvalidRegistration,
    OversizedEntry,
    StaleCursor,
    Unauthorized,
    StaleGeneration,
}

#[derive(Clone, Debug)]
struct CapabilityState {
    key: KeyDigest,
    can_append: bool,
    can_read: bool,
    can_control: bool,
    cursor: u64,
}

/// An active group. Its public keys, which are most of what a group holds,
/// stay on disk; memory keeps their digests.
#[derive(Debug)]
struct StoredGroup {
    capabilities: HashMap<[u8; CAPABILITY_ID_BYTES], CapabilityState>,
    replaced: HashMap<[u8; CAPABILITY_ID_BYTES], ReplacedCapability>,
    permanent_controller: KeyDigest,
    authorization_generation: u64,
    entries: VecDeque<GroupEntry>,
    next_sequence: u64,
    revoked_at: Option<u64>,
    registered_at: u64,
    last_activity_at: u64,
    coordinator_active: bool,
}

impl StoredGroup {
    fn from_record(record: GroupRecord) -> Self {
        Self {
            capabilities: record
                .capabilities
                .into_iter()
                .map(|capability| {
                    (
                        capability.capability_id,
                        CapabilityState {
                            key: capability.public_key.digest(),
                            can_append: capability.can_append,
                            can_read: capability.can_read,
                            can_control: capability.can_control,
                            cursor: capability.cursor,
                        },
                    )
                })
                .collect(),
            replaced: record
                .replaced
                .into_iter()
                .map(|capability| {
                    (
                        capability.capability_id,
                        ReplacedCapability {
                            key: capability.public_key.digest(),
                            replaced_at: capability.replaced_at,
                            replaced_generation: capability.replaced_generation,
                        },
                    )
                })
                .collect(),
            permanent_controller: record.permanent_controller_public_key.digest(),
            authorization_generation: record.authorization_generation,
            entries: record
                .entries
                .into_iter()
                .map(|entry| GroupEntry {
                    sequence: entry.sequence,
                    ciphertext: entry.ciphertext,
                    timestamp: entry.timestamp,
                })
                .collect(),
            next_sequence: record.next_sequence,
            revoked_at: record.revoked_at,
            registered_at: record.registered_at,
            last_activity_at: record.last_activity_at,
            coordinator_active: record.coordinator_active,
        }
    }

    fn ciphertext_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.ciphertext.len())
            .sum()
    }

    fn matches_registration(
        &self,
        capabilities: &[CapabilityRegistration],
        permanent_controller_public_key: PublicKey,
        authorization_generation: u64,
    ) -> bool {
        self.permanent_controller
            .is_of(&permanent_controller_public_key)
            && self.authorization_generation == authorization_generation
            && self.capabilities.len() == capabilities.len()
            && capabilities.iter().all(|capability| {
                self.capabilities
                    .get(&capability.capability_id)
                    .is_some_and(|stored| {
                        stored.key.is_of(&capability.public_key)
                            && stored.can_append == capability.can_append
                            && stored.can_read == capability.can_read
                            && stored.can_control == capability.can_control
                    })
            })
    }

    fn collect_garbage(&mut self) -> usize {
        let Some(minimum_cursor) = self
            .capabilities
            .values()
            .filter(|capability| capability.can_read)
            .map(|capability| capability.cursor)
            .min()
        else {
            return 0;
        };
        let mut freed = 0;
        while self
            .entries
            .front()
            .is_some_and(|entry| entry.sequence <= minimum_cursor)
        {
            if let Some(entry) = self.entries.pop_front() {
                freed += entry.ciphertext.len();
            }
        }
        freed
    }
}

pub struct Store {
    config: Config,
    groups: HashMap<[u8; GROUP_ID_BYTES], StoredGroup>,
    total_bytes: usize,
    journal: GroupJournal,
}
