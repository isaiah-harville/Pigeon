// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use tempfile::tempdir;

use super::protocol::{
    challenge_transcript, gate_group_message, registration_transcript, verify_admission_solution,
    verify_challenge, verify_registration, CapabilityWire, GroupClientMsg, GroupProtocolGate,
    GroupServerMsg,
};
use super::store::{
    CapabilityRegistration, Config, GroupCapability, GroupRegistration, Store, StoreError,
};
use super::{RegistrationAdmission, RegistrationAttempts};
use crate::durable::{
    reclaim_empty_group, CoordinatorJournal, DurableError, GroupJournal, GROUP_DATABASE,
};
use crate::signing::tests::{encode_signature, test_key};
use crate::signing::SigningKey;

mod corpus;
mod delivery;
mod durability;
mod protocol;
mod registration;
mod replaced;

fn config() -> Config {
    Config {
        ttl_secs: 60,
        lease_secs: 60,
        max_groups: 4,
        max_capabilities_per_group: 128,
        max_entry_bytes: 1024,
        max_entries_per_group: 4,
        max_group_bytes: 4096,
        max_total_bytes: 4096,
        max_fetch_batch_bytes: 2048,
        replaced_capability_ttl_secs: 60,
    }
}

pub(super) fn open_store(directory: &tempfile::TempDir, config: Config, now: u64) -> Store {
    Store::durable(config, GroupJournal::open(directory.path()).unwrap(), now).unwrap()
}

fn coordinator_store(directory: &tempfile::TempDir, now: u64) -> crate::coordinator::store::Store {
    let config = crate::coordinator::store::Config {
        max_logs: 1,
        max_candidates_per_log: 4,
        max_candidates_per_epoch: 4,
        max_candidates_per_capability_per_epoch: 4,
        max_candidate_bytes: 128,
        max_log_bytes: 1024,
        max_total_bytes: 1024,
        max_fetch_batch_bytes: 1024,
        ttl_secs: 60,
    };
    crate::coordinator::tests::open_store(directory, config, now)
}

pub(super) fn temp_store(config: Config) -> (tempfile::TempDir, Store) {
    let directory = tempdir().unwrap();
    let store = open_store(&directory, config, 0);
    (directory, store)
}

fn registration(readers: usize) -> GroupRegistration {
    GroupRegistration {
        coordination_id: [9; 32],
        authorization_generation: 0,
        permanent_controller_public_key: test_key(1),
        capabilities: (0..readers)
            .map(|index| CapabilityRegistration {
                capability_id: [(index + 101) as u8; 32],
                public_key: test_key((index + 1) as u8),
                can_append: true,
                can_read: true,
                can_control: index == 0,
            })
            .collect(),
    }
}
