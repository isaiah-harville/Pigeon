// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group relay protocol 9 frames, the JSON the relay speaks on `/group/ws`
//! (`pigeon-relay/src/group/protocol.rs`). The golden files in
//! `proto/relay/group-v9/` are the contract. Outbound frames are built from
//! typed values; an inbound frame is parsed and checked here, and one that is
//! malformed or that this client does not use is an error, as in the app's
//! `GroupRelaySocket`.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pigeon_core::wire_proto as proto;
use serde::{Deserialize, Deserializer, Serialize};
use tokio_tungstenite::tungstenite::Message;

use crate::card;

pub const PROTOCOL_VERSION: u32 = 9;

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
    Append {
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
}

impl ClientFrame {
    pub fn hello() -> Self {
        Self::Hello {
            min_protocol_version: PROTOCOL_VERSION,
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
    Appended {
        sequence: u64,
    },
    Entries {
        #[serde(deserialize_with = "entries")]
        entries: Vec<Entry>,
    },
    Wake,
    Ok,
    Error {
        #[serde(deserialize_with = "untrusted_text")]
        message: String,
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
            Self::Appended { .. } => "appended",
            Self::Entries { .. } => "entries",
            Self::Wake => "wake",
            Self::Ok => "ok",
            Self::Error { .. } => "error",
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
    let entries = Vec::<Entry>::deserialize(deserializer)?;
    if entries.len() <= MAX_ENTRIES {
        Ok(entries)
    } else {
        Err(serde::de::Error::custom("more than 512 entries"))
    }
}

/// Relay error text can reach a person, so it is treated like a contact's
/// name: no control or bidi characters, bounded length.
fn untrusted_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    String::deserialize(deserializer).map(|text| card::sanitize_name(&text))
}
