// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Blob protocol 1 frames on `/blob/ws`, the JSON the relay speaks
//! (`crates/pigeon-relay/src/blob/protocol.rs`). A blob travels in the binary frame
//! after a `put_*` or `blob` text frame. Locators, addresses, and ids are
//! lowercase hex; the signature is base64.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use pigeon_core::BlobPutAuthorization;
use serde::{Deserialize, Deserializer, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

/// The relay's limit on a text frame in either direction.
pub const MAX_TEXT_FRAME_BYTES: usize = 16 * 1024;

pub type Locator = [u8; 32];

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    PutMailbox {
        locator: String,
        recipient: String,
        size: u64,
    },
    PutGroup {
        locator: String,
        coordination_id: String,
        capability_id: String,
        readers: u32,
        signature: String,
        size: u64,
    },
    Get {
        locator: String,
    },
}

impl ClientFrame {
    pub fn hello() -> Self {
        Self::Hello {
            min_protocol_version: PROTOCOL_VERSION,
            max_protocol_version: PROTOCOL_VERSION,
        }
    }

    pub fn put_mailbox(locator: &Locator, recipient: &[u8; 32], size: usize) -> Self {
        Self::PutMailbox {
            locator: hex::encode(locator),
            recipient: hex::encode(recipient),
            size: size as u64,
        }
    }

    pub fn put_group(
        locator: &Locator,
        authorization: &BlobPutAuthorization,
        readers: u32,
        size: usize,
    ) -> Self {
        Self::PutGroup {
            locator: hex::encode(locator),
            coordination_id: hex::encode(authorization.coordination_id),
            capability_id: hex::encode(authorization.capability_id),
            readers,
            signature: B64.encode(authorization.signature.as_bytes()),
            size: size as u64,
        }
    }

    pub fn get(locator: &Locator) -> Self {
        Self::Get {
            locator: hex::encode(locator),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("blob frames always serialize")
    }
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Compatible {
        protocol_version: u32,
    },
    Incompatible {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Stored {
        #[serde(deserialize_with = "locator")]
        locator: Locator,
    },
    /// The blob's bytes follow in the next binary frame.
    Blob {
        #[serde(deserialize_with = "locator")]
        locator: Locator,
        size: u64,
    },
    Missing {
        #[serde(deserialize_with = "locator")]
        locator: Locator,
    },
    Error {
        #[serde(default, deserialize_with = "optional_locator")]
        locator: Option<Locator>,
        reason: Refusal,
    },
}

/// Why the relay refused a request.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// The blob is empty, too large, a different length from its header,
    /// or does not hash to its locator.
    Rejected,
    /// The scope or the relay is full.
    AtCapacity,
    /// The group relay does not know the signing capability.
    Unauthorized,
    /// The relay could not parse the request.
    Protocol,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Rejected => "rejected the blob",
            Self::AtCapacity => "is full",
            Self::Unauthorized => "does not know this member's group capability",
            Self::Protocol => "could not parse the request",
        })
    }
}

/// Parses one text frame from the relay.
pub fn parse(text: &str) -> Result<ServerFrame, String> {
    if text.len() > MAX_TEXT_FRAME_BYTES {
        return Err("relay sent an oversized blob frame".into());
    }
    serde_json::from_str(text).map_err(|_| "relay sent a malformed blob frame".into())
}

fn decode_locator(text: &str) -> Option<Locator> {
    if text.len() != 64 {
        return None;
    }
    hex::decode(text).ok()?.try_into().ok()
}

fn locator<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Locator, D::Error> {
    let text = String::deserialize(deserializer)?;
    decode_locator(&text).ok_or_else(|| serde::de::Error::custom("locator must be 64 hex"))
}

fn optional_locator<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Locator>, D::Error> {
    match Option::<String>::deserialize(deserializer)? {
        Some(text) => decode_locator(&text)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("locator must be 64 hex")),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn locators_that_are_not_32_hex_bytes_are_refused() {
        for frame in [
            json!({"type": "stored", "locator": "3c".repeat(31)}),
            json!({"type": "stored", "locator": "zz".repeat(32)}),
            json!({"type": "blob", "locator": "3c".repeat(32)}),
            json!({"type": "missing"}),
            json!({"type": "error", "locator": "3c", "reason": "rejected"}),
            json!({"type": "error", "reason": "unknown_reason"}),
            json!({"type": "envelope"}),
        ] {
            assert!(parse(&frame.to_string()).is_err(), "accepted {frame}");
        }
    }

    #[test]
    fn an_error_may_omit_its_locator() {
        assert_eq!(
            parse(&json!({"type": "error", "reason": "protocol"}).to_string()),
            Ok(ServerFrame::Error {
                locator: None,
                reason: Refusal::Protocol
            })
        );
    }

    #[test]
    fn an_oversized_text_frame_is_refused_before_parsing() {
        let padded = format!(
            "{{\"type\":\"missing\",\"locator\":\"{}\",\"pad\":\"{}\"}}",
            "3c".repeat(32),
            "x".repeat(MAX_TEXT_FRAME_BYTES)
        );
        assert!(parse(&padded).is_err());
    }
}
