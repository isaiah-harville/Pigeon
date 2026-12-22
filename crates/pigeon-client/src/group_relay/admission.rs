// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Proof-of-work admission for a new group registration. The relay binds its
//! challenge to the signed registration transcript, so the work covers these
//! exact bytes whatever the JSON key order. Matches the relay's
//! `verify_admission_solution` and the app's `GroupRegistrationAdmission`.

use std::sync::atomic::{AtomicBool, Ordering};

use pigeon_core::{wire_proto as proto, SIGNING_PUBLIC_KEY_BYTES};
use sha2::{Digest, Sha256};

const REGISTRATION_DOMAIN: &[u8] = b"pigeon.relay.group.registration.v2";
const ADMISSION_DOMAIN: &[u8] = b"pigeon.relay.group.admission.v1";
const MAX_CAPABILITIES: usize = 128;
/// How many attempts run between checks of the cancel flag.
const CANCEL_CHECK_EVERY: u64 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionError {
    /// The registration's ids, keys, or capability count are not what the
    /// relay accepts.
    Registration,
    Cancelled,
}

/// The bytes the registration signature and the admission work cover.
pub fn transcript(registration: &proto::GroupRelayRegistration) -> Result<Vec<u8>, AdmissionError> {
    if registration.coordination_id.len() != 32
        || registration.permanent_controller_public_key.len() != SIGNING_PUBLIC_KEY_BYTES
        || registration.capabilities.len() > MAX_CAPABILITIES
    {
        return Err(AdmissionError::Registration);
    }
    let mut data = REGISTRATION_DOMAIN.to_vec();
    data.extend_from_slice(&registration.coordination_id);
    data.extend_from_slice(&registration.authorization_generation.to_be_bytes());
    data.extend_from_slice(&registration.permanent_controller_public_key);
    data.extend_from_slice(&(registration.capabilities.len() as u32).to_be_bytes());
    for capability in &registration.capabilities {
        if capability.capability_id.len() != 32
            || capability.public_key.len() != SIGNING_PUBLIC_KEY_BYTES
        {
            return Err(AdmissionError::Registration);
        }
        data.extend_from_slice(&capability.capability_id);
        data.extend_from_slice(&capability.public_key);
        data.extend([
            u8::from(capability.can_append),
            u8::from(capability.can_read),
            u8::from(capability.can_control),
        ]);
    }
    Ok(data)
}

/// The first big-endian counter whose admission hash starts with
/// `difficulty` zero bits. It runs until it finds one or `cancel` is set.
pub fn solve(
    transcript: &[u8],
    challenge: &[u8; 32],
    difficulty: u8,
    cancel: &AtomicBool,
) -> Result<[u8; 8], AdmissionError> {
    let prefix = Sha256::new()
        .chain_update(ADMISSION_DOMAIN)
        .chain_update(challenge)
        .chain_update(Sha256::digest(transcript));
    for counter in 0..=u64::MAX {
        if counter % CANCEL_CHECK_EVERY == 0 && cancel.load(Ordering::Relaxed) {
            return Err(AdmissionError::Cancelled);
        }
        let solution = counter.to_be_bytes();
        let digest = prefix.clone().chain_update(solution).finalize();
        if leading_zero_bits(&digest) >= u32::from(difficulty) {
            return Ok(solution);
        }
    }
    unreachable!("some 64-bit counter meets a difficulty of at most 32 bits")
}

fn leading_zero_bits(digest: &[u8]) -> u32 {
    let mut bits = 0;
    for byte in digest {
        bits += byte.leading_zeros();
        if *byte != 0 {
            break;
        }
    }
    bits
}
