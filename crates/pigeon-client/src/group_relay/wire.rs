// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group relay protocol 9 and 10 frames, the JSON the relay speaks on
//! `/group/ws` (`crates/pigeon-relay/src/group/protocol.rs`). The golden files in
//! `proto/relay/group-v9/` and `group-v10/` are the contract. Outbound frames are built from
//! typed values; an inbound frame is parsed and checked here, and one that is
//! malformed or that this client does not use is an error, as in the app's
//! `GroupRelaySocket`.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::{wire_proto as proto, SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
use serde::{Deserialize, Deserializer, Serialize};
use tokio_tungstenite::tungstenite::Message;

use crate::card;

/// The oldest protocol this client speaks; a relay on it gets no quiet
/// appends or signals.
pub const MIN_PROTOCOL_VERSION: u32 = 9;
pub const PROTOCOL_VERSION: u32 = 10;

/// The relay's largest group frame (`MAX_GROUP_FRAME_BYTES`): a base64 MLS
/// object of up to 4 MiB plus a 256 KiB envelope, and 64 KiB of JSON.
pub const MAX_FRAME_BYTES: usize = (4 * 1024 * 1024 + 256 * 1024_usize).div_ceil(3) * 4 + 64 * 1024;

/// The most entries one `entries` frame may carry.
const MAX_ENTRIES: usize = 512;
/// The hardest admission work a relay may ask for.
const MAX_DIFFICULTY: u8 = 32;

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Capability {
    pub capability_id: String,
    pub public_key: String,
    pub can_append: bool,
    pub can_read: bool,
    pub can_control: bool,
}

impl From<&proto::GroupRelayCapability> for Capability {
    fn from(capability: &proto::GroupRelayCapability) -> Self {
        Self {
            capability_id: hex::encode(&capability.capability_id),
            public_key: hex::encode(&capability.public_key),
            can_append: capability.can_append,
            can_read: capability.can_read,
            can_control: capability.can_control,
        }
    }
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Register {
        coordination_id: String,
        authorization_generation: u64,
        permanent_controller_public_key: String,
        capabilities: Vec<Capability>,
        signature: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        admission_solution: Option<String>,
    },
    Authenticate {
        coordination_id: String,
        capability_id: String,
    },
    Auth {
        signature: String,
    },
    /// `quiet` only on a protocol 10 session.
    Append {
        ciphertext: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        quiet: Option<bool>,
    },
    /// Protocol 10: for the group's other open sessions, never stored.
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
        capabilities: Vec<Capability>,
    },
    RevokeGroup {
        expected_generation: u64,
    },
    /// Asks for the relay coordinator's public key; needs no authentication.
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

impl ClientFrame {
    pub fn hello() -> Self {
        Self::Hello {
            min_protocol_version: MIN_PROTOCOL_VERSION,
            max_protocol_version: PROTOCOL_VERSION,
        }
    }

    /// A registration, with the admission work's 8-byte answer when the relay
    /// asked for it.
    pub fn register(
        registration: &proto::GroupRelayRegistration,
        admission_solution: Option<[u8; 8]>,
    ) -> Self {
        Self::Register {
            coordination_id: hex::encode(&registration.coordination_id),
            authorization_generation: registration.authorization_generation,
            permanent_controller_public_key: hex::encode(
                &registration.permanent_controller_public_key,
            ),
            capabilities: registration.capabilities.iter().map(Into::into).collect(),
            signature: B64.encode(&registration.signature),
            admission_solution: admission_solution.map(|solution| B64.encode(solution)),
        }
    }

    pub fn authenticate(coordination_id: &[u8; 32], capability_id: &[u8; 32]) -> Self {
        Self::Authenticate {
            coordination_id: hex::encode(coordination_id),
            capability_id: hex::encode(capability_id),
        }
    }

    pub fn auth(signature: &[u8]) -> Self {
        Self::Auth {
            signature: B64.encode(signature),
        }
    }

    pub fn append(ciphertext: &[u8]) -> Self {
        Self::Append {
            ciphertext: B64.encode(ciphertext),
            quiet: None,
        }
    }

    pub fn append_quiet(ciphertext: &[u8]) -> Self {
        Self::Append {
            ciphertext: B64.encode(ciphertext),
            quiet: Some(true),
        }
    }

    pub fn signal(ciphertext: &[u8]) -> Self {
        Self::Signal {
            ciphertext: B64.encode(ciphertext),
        }
    }

    pub fn coordinator_submit(claimed_base_epoch: u64, candidate: &[u8]) -> Self {
        Self::CoordinatorSubmit {
            claimed_base_epoch,
            candidate: B64.encode(candidate),
        }
    }

    pub fn deposit_welcome(locator: &[u8; 32], welcome: &[u8], readers: u32) -> Self {
        Self::DepositWelcome {
            locator: hex::encode(locator),
            welcome: B64.encode(welcome),
            readers,
        }
    }

    pub fn fetch_welcome(locator: &[u8; 32]) -> Self {
        Self::FetchWelcome {
            locator: hex::encode(locator),
        }
    }

    pub fn to_message(&self) -> Message {
        Message::Text(serde_json::to_string(self).expect("client frames always serialize"))
    }
}

/// One group log entry, its ciphertext decoded.
#[derive(Deserialize, Debug, PartialEq, Eq)]
pub struct Entry {
    pub sequence: u64,
    #[serde(deserialize_with = "base64")]
    pub ciphertext: Vec<u8>,
    pub timestamp: u64,
}

/// The relay coordinator's signed statement that it placed a candidate at
/// `sequence` in the group's order. Only the core checks the signature.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    #[serde(deserialize_with = "hex32")]
    pub coordination_id: [u8; 32],
    pub sequence: u64,
    #[serde(deserialize_with = "hex32")]
    pub prior_receipt_hash: [u8; 32],
    pub claimed_base_epoch: u64,
    #[serde(deserialize_with = "hex32")]
    pub entry_hash: [u8; 32],
    #[serde(deserialize_with = "signature")]
    pub signature: Vec<u8>,
}

/// One ordered commit candidate and its receipt.
#[derive(Deserialize, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub receipt: Receipt,
    #[serde(deserialize_with = "base64")]
    pub candidate: Vec<u8>,
    pub timestamp: u64,
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Compatible {
        protocol_version: u32,
        #[serde(default)]
        relay_version: Option<String>,
    },
    Incompatible {
        protocol_version: u32,
        #[serde(default)]
        relay_version: Option<String>,
    },
    Challenge {
        #[serde(deserialize_with = "nonce")]
        nonce: [u8; 32],
    },
    RegistrationChallenge {
        #[serde(deserialize_with = "nonce")]
        nonce: [u8; 32],
        #[serde(deserialize_with = "difficulty")]
        difficulty: u8,
    },
    Registered,
    /// The relay replaced the capability this session authenticated with:
    /// it may only read the coordinator log.
    Replaced,
    Appended {
        sequence: u64,
    },
    Entries {
        #[serde(deserialize_with = "entries")]
        entries: Vec<Entry>,
    },
    Wake,
    /// Another session's `signal`: not in the log, never acknowledged.
    Signal {
        #[serde(deserialize_with = "base64")]
        ciphertext: Vec<u8>,
    },
    Ok,
    Error {
        #[serde(deserialize_with = "untrusted_text")]
        message: String,
    },
    CoordinatorKey {
        #[serde(deserialize_with = "coordinator_key")]
        public_key: Vec<u8>,
    },
    CoordinatorReceipt {
        receipt: Receipt,
    },
    CoordinatorCandidates {
        #[serde(deserialize_with = "candidates")]
        candidates: Vec<Candidate>,
    },
    WelcomeDeposited {
        #[serde(deserialize_with = "locator")]
        locator: [u8; 32],
    },
    WelcomeDrop {
        #[serde(deserialize_with = "locator")]
        locator: [u8; 32],
        #[serde(deserialize_with = "welcome")]
        welcome: Vec<u8>,
    },
    WelcomeMissing {
        #[serde(deserialize_with = "locator")]
        locator: [u8; 32],
    },
}

impl ServerFrame {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Compatible { .. } => "compatible",
            Self::Incompatible { .. } => "incompatible",
            Self::Challenge { .. } => "challenge",
            Self::RegistrationChallenge { .. } => "registration_challenge",
            Self::Registered => "registered",
            Self::Replaced => "replaced",
            Self::Appended { .. } => "appended",
            Self::Entries { .. } => "entries",
            Self::Wake => "wake",
            Self::Signal { .. } => "signal",
            Self::Ok => "ok",
            Self::Error { .. } => "error",
            Self::CoordinatorKey { .. } => "coordinator_key",
            Self::CoordinatorReceipt { .. } => "coordinator_receipt",
            Self::CoordinatorCandidates { .. } => "coordinator_candidates",
            Self::WelcomeDeposited { .. } => "welcome_deposited",
            Self::WelcomeDrop { .. } => "welcome_drop",
            Self::WelcomeMissing { .. } => "welcome_missing",
        }
    }
}

/// Parses one WebSocket message. Control frames yield `None`. A data frame
/// that is malformed, or of a type this client does not use, is an error.
pub fn parse(message: &Message) -> Result<Option<ServerFrame>, String> {
    let bytes = match message {
        Message::Text(text) => text.as_bytes(),
        Message::Binary(bytes) => bytes.as_slice(),
        _ => return Ok(None),
    };
    serde_json::from_slice(bytes)
        .map(Some)
        .map_err(|_| "group relay sent a malformed or unexpected frame".into())
}

fn nonce<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
    let text = String::deserialize(deserializer)?;
    B64.decode(text)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| serde::de::Error::custom("nonce must be 32 base64 bytes"))
}

fn locator<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
    let text = String::deserialize(deserializer)?;
    hex::decode(text)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| serde::de::Error::custom("locator must be 32 hex bytes"))
}

fn welcome<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let welcome = base64(deserializer)?;
    if welcome.is_empty() {
        Err(serde::de::Error::custom("welcome drop is empty"))
    } else {
        Ok(welcome)
    }
}

fn difficulty<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let difficulty = u8::deserialize(deserializer)?;
    if difficulty <= MAX_DIFFICULTY {
        Ok(difficulty)
    } else {
        Err(serde::de::Error::custom(
            "admission difficulty above 32 bits",
        ))
    }
}

fn base64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    B64.decode(text)
        .map_err(|_| serde::de::Error::custom("ciphertext must be base64"))
}

fn entries<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Entry>, D::Error> {
    bounded(Vec::<Entry>::deserialize(deserializer)?)
}

fn candidates<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Candidate>, D::Error> {
    bounded(Vec::<Candidate>::deserialize(deserializer)?)
}

fn bounded<T, E: serde::de::Error>(page: Vec<T>) -> Result<Vec<T>, E> {
    if page.len() <= MAX_ENTRIES {
        Ok(page)
    } else {
        Err(E::custom("more than 512 entries"))
    }
}

fn hex_bytes<'de, D: Deserializer<'de>>(
    deserializer: D,
    length: usize,
) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    hex::decode(text)
        .ok()
        .filter(|bytes| bytes.len() == length)
        .ok_or_else(|| serde::de::Error::custom(format!("expected {length} hex bytes")))
}

fn hex32<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 32], D::Error> {
    hex_bytes(deserializer, 32).map(|bytes| bytes.try_into().expect("length checked"))
}

fn coordinator_key<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    hex_bytes(deserializer, SIGNING_PUBLIC_KEY_BYTES)
}

fn signature<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let bytes = base64(deserializer)?;
    if bytes.len() == SIGNATURE_BYTES {
        Ok(bytes)
    } else {
        Err(serde::de::Error::custom("signature has the wrong length"))
    }
}

/// Relay error text can reach a person, so it is treated like a contact's
/// name: no control or bidi characters, bounded length.
fn untrusted_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    String::deserialize(deserializer).map(|text| card::sanitize_name(&text))
}
