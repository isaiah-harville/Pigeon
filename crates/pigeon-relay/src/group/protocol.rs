// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::coordinator::protocol::{CandidateWire, ReceiptWire};
use crate::group::store::{CapabilityRegistration, GroupCapability, GroupRegistration, StoreError};
use crate::signing::{PublicKey, Signature, PUBLIC_KEY_BYTES};

pub const GROUP_PROTOCOL_MIN_VERSION: u32 = 9;
pub const GROUP_PROTOCOL_MAX_VERSION: u32 = 10;
/// The first protocol with quiet appends and `signal`.
pub const GROUP_SIGNAL_PROTOCOL_VERSION: u32 = 10;
pub const GROUP_REGISTRATION_DOMAIN: &[u8] = b"pigeon.relay.group.registration.v2";
pub const GROUP_CHALLENGE_DOMAIN: &[u8] = b"pigeon.relay.group.challenge.v2";
pub const GROUP_ADMISSION_DOMAIN: &[u8] = b"pigeon.relay.group.admission.v1";
pub const BLOB_PUT_DOMAIN: &[u8] = b"pigeon/blob-put/v1";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct CapabilityWire {
    pub capability_id: String,
    pub public_key: String,
    pub can_append: bool,
    pub can_read: bool,
    pub can_control: bool,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GroupClientMsg {
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Register {
        coordination_id: String,
        authorization_generation: u64,
        permanent_controller_public_key: String,
        capabilities: Vec<CapabilityWire>,
        signature: String,
        admission_solution: Option<String>,
    },
    Authenticate {
        coordination_id: String,
        capability_id: String,
    },
    Auth {
        signature: String,
    },
    /// `quiet: true` (protocol 10) stores the entry without a push.
    Append {
        ciphertext: String,
        quiet: Option<bool>,
    },
    /// Protocol 10: hands the ciphertext to the group's other open protocol
    /// 10 readers. Never stored, pushed, or logged.
    Signal {
        ciphertext: String,
    },
    Fetch {
        after_cursor: u64,
    },
    Advance {
        sequence: u64,
    },
    ReplaceCapabilities {
        expected_generation: u64,
        new_generation: u64,
        permanent_controller_public_key: String,
        capabilities: Vec<CapabilityWire>,
    },
    RevokeGroup {
        expected_generation: u64,
    },
    RegisterPush {
        token: String,
    },
    UnregisterPush {
        token: String,
    },
    CoordinatorKey,
    CoordinatorSubmit {
        claimed_base_epoch: u64,
        candidate: String,
    },
    CoordinatorFetch {
        after_sequence: u64,
    },
    DepositWelcome {
        locator: String,
        welcome: String,
        readers: u32,
    },
    FetchWelcome {
        locator: String,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GroupServerMsg {
    Compatible {
        protocol_version: u32,
        relay_version: String,
    },
    Incompatible {
        protocol_version: u32,
        relay_version: String,
    },
    Challenge {
        nonce: String,
    },
    RegistrationChallenge {
        nonce: String,
        difficulty: u8,
    },
    Registered,
    /// The capability authenticated was replaced: this session may only
    /// read the coordinator log.
    Replaced,
    Appended {
        sequence: u64,
    },
    Entries {
        entries: Vec<GroupEntryWire>,
    },
    Wake,
    /// A `signal` from another session of the group. It has no sequence:
    /// it is not in the log and is never acknowledged.
    Signal {
        ciphertext: String,
    },
    Ok,
    Error {
        message: String,
    },
    CoordinatorKey {
        public_key: String,
    },
    CoordinatorReceipt {
        receipt: ReceiptWire,
    },
    CoordinatorCandidates {
        candidates: Vec<CandidateWire>,
    },
    WelcomeDeposited {
        locator: String,
    },
    WelcomeDrop {
        locator: String,
        welcome: String,
    },
    WelcomeMissing {
        locator: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct GroupEntryWire {
    pub sequence: u64,
    pub ciphertext: String,
    pub timestamp: u64,
}

pub enum GroupProtocolGate {
    Reply(GroupServerMsg),
    Proceed(GroupClientMsg),
}

/// `negotiated` is the session's protocol once `hello` has chosen one: the
/// highest version both sides speak.
pub fn gate_group_message(
    message: GroupClientMsg,
    negotiated: &mut Option<u32>,
) -> GroupProtocolGate {
    match message {
        GroupClientMsg::Hello {
            min_protocol_version,
            max_protocol_version,
        } if negotiated.is_none() => {
            let version = max_protocol_version.min(GROUP_PROTOCOL_MAX_VERSION);
            if version >= min_protocol_version.max(GROUP_PROTOCOL_MIN_VERSION) {
                *negotiated = Some(version);
                GroupProtocolGate::Reply(GroupServerMsg::Compatible {
                    protocol_version: version,
                    relay_version: env!("CARGO_PKG_VERSION").into(),
                })
            } else {
                GroupProtocolGate::Reply(GroupServerMsg::Incompatible {
                    protocol_version: GROUP_PROTOCOL_MAX_VERSION,
                    relay_version: env!("CARGO_PKG_VERSION").into(),
                })
            }
        }
        GroupClientMsg::Hello { .. } => GroupProtocolGate::Reply(GroupServerMsg::Error {
            message: "protocol already negotiated".into(),
        }),
        other if negotiated.is_some() => GroupProtocolGate::Proceed(other),
        _ => GroupProtocolGate::Reply(GroupServerMsg::Error {
            message: "protocol negotiation required".into(),
        }),
    }
}

pub fn verify_registration(
    coordination_id: &str,
    authorization_generation: u64,
    permanent_controller_public_key: &str,
    capabilities: &[CapabilityWire],
    signature: &str,
) -> Result<GroupRegistration, StoreError> {
    let coordination_id = decode_fixed(coordination_id)?;
    let capabilities = capabilities
        .iter()
        .map(decode_capability)
        .collect::<Result<Vec<_>, _>>()?;
    let permanent_controller_public_key = decode_public_key(permanent_controller_public_key)?;
    if !capabilities.iter().any(|capability| {
        capability.can_control && capability.public_key == permanent_controller_public_key
    }) {
        return Err(StoreError::InvalidRegistration);
    }
    let signature = decode_signature(signature)?;
    let transcript = registration_transcript(
        coordination_id,
        authorization_generation,
        permanent_controller_public_key,
        &capabilities,
    );
    let valid_signers = capabilities
        .iter()
        .filter(|capability| capability.can_control)
        .filter(|capability| capability.public_key.verify(&transcript, &signature))
        .count();
    if valid_signers != 1 {
        return Err(StoreError::Unauthorized);
    }
    Ok(GroupRegistration {
        coordination_id,
        authorization_generation,
        permanent_controller_public_key,
        capabilities,
    })
}

pub fn verify_challenge(capability: &GroupCapability, nonce: &[u8; 32], signature: &str) -> bool {
    decode_signature(signature).is_ok_and(|signature| {
        capability
            .public_key
            .verify(&challenge_transcript(capability, nonce), &signature)
    })
}

pub fn registration_transcript(
    coordination_id: [u8; 32],
    authorization_generation: u64,
    permanent_controller_public_key: PublicKey,
    capabilities: &[CapabilityRegistration],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        GROUP_REGISTRATION_DOMAIN.len()
            + 44
            + PUBLIC_KEY_BYTES
            + capabilities.len() * (35 + PUBLIC_KEY_BYTES),
    );
    transcript.extend_from_slice(GROUP_REGISTRATION_DOMAIN);
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(&authorization_generation.to_be_bytes());
    transcript.extend_from_slice(permanent_controller_public_key.as_bytes());
    transcript.extend_from_slice(&(capabilities.len() as u32).to_be_bytes());
    for capability in capabilities {
        transcript.extend_from_slice(&capability.capability_id);
        transcript.extend_from_slice(capability.public_key.as_bytes());
        transcript.push(capability.can_append.into());
        transcript.push(capability.can_read.into());
        transcript.push(capability.can_control.into());
    }
    transcript
}

pub fn verify_admission_solution(
    challenge: &[u8; 32],
    registration_transcript: &[u8],
    solution: &[u8; 8],
    difficulty: u8,
) -> bool {
    let registration_hash = Sha256::digest(registration_transcript);
    let mut hash = Sha256::new();
    hash.update(GROUP_ADMISSION_DOMAIN);
    hash.update(challenge);
    hash.update(registration_hash);
    hash.update(solution);
    let digest = hash.finalize();
    let full_bytes = usize::from(difficulty / 8);
    let remaining_bits = difficulty % 8;
    digest[..full_bytes].iter().all(|byte| *byte == 0)
        && (remaining_bits == 0 || digest[full_bytes] >> (8 - remaining_bits) == 0)
}

pub fn challenge_transcript(capability: &GroupCapability, nonce: &[u8; 32]) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(GROUP_CHALLENGE_DOMAIN.len() + 96);
    transcript.extend_from_slice(GROUP_CHALLENGE_DOMAIN);
    transcript.extend_from_slice(&capability.coordination_id);
    transcript.extend_from_slice(&capability.capability_id);
    transcript.extend_from_slice(nonce);
    transcript
}

/// What an appending capability signs to store an attachment blob for its
/// group (blob protocol 1, `put_group`): ML-DSA-65, empty context, as every
/// relay transcript, over
/// `"pigeon/blob-put/v1" || coordination_id (32) || capability_id (32) ||
/// locator (32) || u32be(readers)`.
/// No nonce: the locator names the blob's bytes, so a replay can only store
/// the same blob again.
pub fn blob_put_transcript(
    capability: &GroupCapability,
    locator: &[u8; 32],
    readers: u32,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(BLOB_PUT_DOMAIN.len() + 100);
    transcript.extend_from_slice(BLOB_PUT_DOMAIN);
    transcript.extend_from_slice(&capability.coordination_id);
    transcript.extend_from_slice(&capability.capability_id);
    transcript.extend_from_slice(locator);
    transcript.extend_from_slice(&readers.to_be_bytes());
    transcript
}

pub fn verify_blob_put(
    capability: &GroupCapability,
    locator: &[u8; 32],
    readers: u32,
    signature: &Signature,
) -> bool {
    capability.public_key.verify(
        &blob_put_transcript(capability, locator, readers),
        signature,
    )
}

pub fn decode_capability(
    capability: &CapabilityWire,
) -> Result<CapabilityRegistration, StoreError> {
    let public_key = decode_public_key(&capability.public_key)?;
    let capability_id = decode_fixed(&capability.capability_id)?;
    Ok(CapabilityRegistration {
        capability_id,
        public_key,
        can_append: capability.can_append,
        can_read: capability.can_read,
        can_control: capability.can_control,
    })
}

pub fn decode_group_capability(
    coordination_id: &str,
    capability_id: &str,
) -> Result<([u8; 32], [u8; 32]), StoreError> {
    Ok((decode_fixed(coordination_id)?, decode_fixed(capability_id)?))
}

/// Anything but an ML-DSA-65 key, including a 32-byte Ed25519 key, is an
/// invalid registration.
pub fn decode_public_key(encoded: &str) -> Result<PublicKey, StoreError> {
    PublicKey::from_hex(encoded).ok_or(StoreError::InvalidRegistration)
}

fn decode_fixed(encoded: &str) -> Result<[u8; 32], StoreError> {
    let bytes = hex::decode(encoded).map_err(|_| StoreError::InvalidRegistration)?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| StoreError::InvalidRegistration)
}

fn decode_signature(encoded: &str) -> Result<Signature, StoreError> {
    Signature::from_base64(encoded).ok_or(StoreError::InvalidRegistration)
}
