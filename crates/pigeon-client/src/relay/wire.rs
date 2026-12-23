// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Mailbox protocol 5 and 6 frames, the same JSON the relay speaks
//! (`crates/pigeon-relay/src/mailbox/protocol.rs`). Outbound frames are built from
//! typed values; inbound frames are parsed and checked here, so the hub only
//! ever handles a well-formed [`ServerFrame`].

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use pigeon_core::{Signature, SigningPublicKey};
use serde::{Deserialize, Deserializer, Serialize};
use tokio_tungstenite::tungstenite::Message;

use crate::card;

/// The oldest protocol this client speaks; a relay on it gets no quiet or
/// live publishes.
pub const MIN_PROTOCOL_VERSION: u32 = 5;
pub const PROTOCOL_VERSION: u32 = 6;

/// The relay's limit on one stored ciphertext, in base64 characters.
pub const MAX_CIPHERTEXT_CHARS: usize = 256 * 1024;

/// The largest frame a relay sends: an envelope of the largest ciphertext
/// plus its id, timestamp, and field names (the relay's
/// `MAX_MAILBOX_FRAME_BYTES`).
pub const MAX_FRAME_BYTES: usize = MAX_CIPHERTEXT_CHARS + 1024;

/// The `detail` of the `ok` that answers `unregister_push`.
pub const PUSH_UNREGISTERED: &str = "push unregistered";

const NONCE_BYTES: usize = 32;
const MAX_ID_CHARS: usize = 128;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame<'a> {
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    Subscribe {
        mailbox: String,
    },
    /// The ML-DSA-65 public key whose address is the mailbox (hex) and its
    /// signature over the challenge (base64).
    Auth {
        public_key: String,
        signature: String,
    },
    Ack {
        id: &'a str,
    },
    /// An APNs device token for the authenticated mailbox, so the relay
    /// wakes the device on each ordinary deposit.
    RegisterPush {
        token: &'a str,
    },
    /// Takes a token back. The relay answers `ok` with
    /// [`PUSH_UNREGISTERED`], also when it holds none.
    UnregisterPush {
        token: &'a str,
    },
    /// `delivery` only on a protocol 6 session.
    Publish {
        recipient: String,
        ciphertext: &'a str,
        request_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        delivery: Option<Delivery>,
    },
    /// A sealed group invite envelope for an invite or reply inbox. The
    /// request id is the core's outbound item id, a UUID.
    InvitePublish {
        recipient: String,
        ciphertext: &'a str,
        request_id: &'a str,
    },
    /// Reads an invite or reply inbox; the relay then challenges for the
    /// inbox key, as for `subscribe`.
    InviteSubscribe {
        mailbox: String,
    },
}

/// A protocol 6 `publish` that is not an ordinary entry (ADR 0014).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// Stored, but the relay sends no push.
    Quiet,
    /// Never stored: the relay hands it to the recipient's open protocol 6
    /// subscriptions as a `signal`.
    Live,
}

impl ClientFrame<'_> {
    pub fn hello() -> Self {
        Self::Hello {
            min_protocol_version: MIN_PROTOCOL_VERSION,
            max_protocol_version: PROTOCOL_VERSION,
        }
    }

    pub fn subscribe(mailbox: &[u8; 32]) -> Self {
        Self::Subscribe {
            mailbox: hex::encode(mailbox),
        }
    }

    pub fn invite_subscribe(mailbox: &[u8; 32]) -> Self {
        Self::InviteSubscribe {
            mailbox: hex::encode(mailbox),
        }
    }

    pub fn auth(public_key: &SigningPublicKey, signature: &Signature) -> Self {
        Self::Auth {
            public_key: hex::encode(public_key.as_bytes()),
            signature: B64.encode(signature.as_bytes()),
        }
    }

    pub fn to_message(&self) -> Message {
        Message::Text(serde_json::to_string(self).expect("client frames always serialize"))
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
    Challenge {
        #[serde(deserialize_with = "nonce")]
        nonce: [u8; NONCE_BYTES],
    },
    /// The ciphertext stays base64 here: the relay stores whatever a sender
    /// deposited, so an undecodable one is acked and dropped by the hub rather
    /// than failing the whole socket.
    Envelope {
        #[serde(deserialize_with = "id")]
        id: String,
        #[serde(deserialize_with = "ciphertext")]
        ciphertext: String,
    },
    /// A `live` publish for this subscription. It was never stored, so it
    /// has no id and is never acknowledged.
    Signal {
        #[serde(deserialize_with = "ciphertext")]
        ciphertext: String,
    },
    Published {
        #[serde(default, deserialize_with = "optional_id")]
        request_id: Option<String>,
    },
    Ok {
        #[serde(default)]
        detail: Option<String>,
    },
    Error {
        #[serde(deserialize_with = "untrusted_text")]
        message: String,
        #[serde(default, deserialize_with = "optional_id")]
        request_id: Option<String>,
    },
    /// A frame type this client does not use. Ignored, so a relay can add
    /// frames without breaking older clients.
    #[serde(other)]
    Other,
}

impl ServerFrame {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Compatible { .. } => "compatible",
            Self::Incompatible { .. } => "incompatible",
            Self::Challenge { .. } => "challenge",
            Self::Envelope { .. } => "envelope",
            Self::Signal { .. } => "signal",
            Self::Published { .. } => "published",
            Self::Ok { .. } => "ok",
            Self::Error { .. } => "error",
            Self::Other => "an unknown frame",
        }
    }
}

/// Parses one WebSocket message. Control frames yield `None`; a data frame
/// that is not a well-formed relay frame is a protocol error.
pub fn parse(message: &Message) -> Result<Option<ServerFrame>, String> {
    let bytes = match message {
        Message::Text(text) => text.as_bytes(),
        Message::Binary(bytes) => bytes.as_slice(),
        _ => return Ok(None),
    };
    serde_json::from_slice(bytes)
        .map(Some)
        .map_err(|_| "relay sent a malformed frame".into())
}

fn nonce<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; NONCE_BYTES], D::Error> {
    let text = String::deserialize(deserializer)?;
    B64.decode(text)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| serde::de::Error::custom("challenge nonce must be 32 base64 bytes"))
}

fn id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let id = String::deserialize(deserializer)?;
    if is_valid_id(&id) {
        Ok(id)
    } else {
        Err(serde::de::Error::custom("invalid id"))
    }
}

fn optional_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    match Option::<String>::deserialize(deserializer)? {
        Some(id) if !is_valid_id(&id) => Err(serde::de::Error::custom("invalid id")),
        id => Ok(id),
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_CHARS && id.bytes().all(|b| b.is_ascii_graphic())
}

fn ciphertext<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let ciphertext = String::deserialize(deserializer)?;
    if ciphertext.len() <= MAX_CIPHERTEXT_CHARS {
        Ok(ciphertext)
    } else {
        Err(serde::de::Error::custom(
            "ciphertext exceeds the relay limit",
        ))
    }
}

/// Relay error text reaches the terminal, so it gets the same treatment as a
/// contact's name: no control or bidi characters, bounded length.
fn untrusted_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    String::deserialize(deserializer).map(|text| card::sanitize_name(&text))
}

#[cfg(test)]
mod tests {
    use pigeon_core::SigningKeypair;
    use serde_json::{Value, json};

    use super::*;

    fn server(value: Value) -> Result<Option<ServerFrame>, String> {
        parse(&Message::Text(value.to_string()))
    }

    fn client(frame: ClientFrame) -> Value {
        let Message::Text(text) = frame.to_message() else {
            unreachable!()
        };
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn client_frames_match_the_relay_protocol() {
        let key = SigningKeypair::from_seed(&[3; 32]);
        let signature = key.sign(b"nonce");
        assert_eq!(
            client(ClientFrame::hello()),
            json!({"type": "hello", "min_protocol_version": 5, "max_protocol_version": 6})
        );
        assert_eq!(
            client(ClientFrame::subscribe(&[0xab; 32])),
            json!({"type": "subscribe", "mailbox": "ab".repeat(32)})
        );
        assert_eq!(
            client(ClientFrame::auth(&key.public_key(), &signature)),
            json!({
                "type": "auth",
                "public_key": hex::encode(key.public_key().as_bytes()),
                "signature": B64.encode(signature.as_bytes()),
            })
        );
        assert_eq!(
            client(ClientFrame::Publish {
                recipient: "cd".repeat(32),
                ciphertext: "AAAA",
                request_id: "item-1",
                delivery: None,
            }),
            json!({"type": "publish", "recipient": "cd".repeat(32), "ciphertext": "AAAA", "request_id": "item-1"})
        );
    }

    #[test]
    fn relay_frames_parse_into_typed_values() {
        let nonce = [9u8; 32];
        assert_eq!(
            server(json!({"type": "challenge", "nonce": B64.encode(nonce)})),
            Ok(Some(ServerFrame::Challenge { nonce }))
        );
        assert_eq!(
            server(
                json!({"type": "envelope", "id": "00000000000000a1", "ciphertext": "AAAA", "ts": 1})
            ),
            Ok(Some(ServerFrame::Envelope {
                id: "00000000000000a1".into(),
                ciphertext: "AAAA".into()
            }))
        );
        assert_eq!(
            server(
                json!({"type": "compatible", "protocol_version": 5, "relay_version": "x", "min_protocol_version": 5, "max_protocol_version": 5})
            ),
            Ok(Some(ServerFrame::Compatible {
                protocol_version: 5
            }))
        );
        assert_eq!(
            server(json!({"type": "ok", "detail": "subscribed"})),
            Ok(Some(ServerFrame::Ok {
                detail: Some("subscribed".into())
            }))
        );
        assert_eq!(
            server(json!({"type": "published", "id": "1"})),
            Ok(Some(ServerFrame::Published { request_id: None }))
        );
        assert_eq!(
            server(json!({"type": "registered_push"})),
            Ok(Some(ServerFrame::Other))
        );
        assert_eq!(parse(&Message::Ping(Vec::new())), Ok(None));
    }

    #[test]
    fn malformed_relay_frames_are_refused() {
        for frame in [
            json!({"type": "challenge", "nonce": B64.encode([0u8; 31])}),
            json!({"type": "challenge", "nonce": "not base64!"}),
            json!({"type": "envelope", "id": "", "ciphertext": "AAAA"}),
            json!({"type": "envelope", "id": "x".repeat(MAX_ID_CHARS + 1), "ciphertext": "AAAA"}),
            json!({"type": "envelope", "id": "1", "ciphertext": "A".repeat(MAX_CIPHERTEXT_CHARS + 1)}),
            json!({"type": "envelope", "id": "1"}),
            json!({"type": "published", "request_id": "bad id"}),
            json!({"type": "compatible"}),
            json!(["not", "an", "object"]),
        ] {
            assert!(server(frame.clone()).is_err(), "accepted {frame}");
        }
        assert!(parse(&Message::Text("{".into())).is_err());
    }

    #[test]
    fn relay_error_text_cannot_drive_the_terminal() {
        let Ok(Some(ServerFrame::Error { message, .. })) = server(json!({
            "type": "error",
            "message": "bad\u{1b}[2J\u{202E}request",
        })) else {
            panic!("error frame did not parse");
        };
        assert_eq!(message, "bad[2Jrequest");
    }
}
