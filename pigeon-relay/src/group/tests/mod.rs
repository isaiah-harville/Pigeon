// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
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

mod delivery;
mod durability;
mod protocol;
mod registration;

fn config() -> Config {
    Config {
        ttl_secs: 60,
        lease_secs: 60,
        max_groups: 4,
        max_capabilities_per_group: 128,
        max_entry_bytes: 1024,
        max_entries_per_group: 4,
        max_total_bytes: 4096,
        max_fetch_batch_bytes: 2048,
    }
}

pub(super) fn temp_store(config: Config) -> (tempfile::TempDir, Store) {
    let directory = tempdir().unwrap();
    let store = Store::durable(config, GroupJournal::open(directory.path()).unwrap(), 0).unwrap();
    (directory, store)
}

fn registration(readers: usize) -> GroupRegistration {
    GroupRegistration {
        coordination_id: [9; 32],
        authorization_generation: 0,
        permanent_controller_public_key: [1; 32],
        capabilities: (0..readers)
            .map(|index| CapabilityRegistration {
                capability_id: [(index + 101) as u8; 32],
                public_key: [(index + 1) as u8; 32],
                can_append: true,
                can_read: true,
                can_control: index == 0,
            })
            .collect(),
    }
}
