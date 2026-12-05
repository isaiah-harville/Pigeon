// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Mailbox JSON frames exchanged over the WebSocket at `/ws`.
//! Addresses are hex SHA-256 digests of the owner's ML-DSA-65 public key (see
//! `mailbox_address`); ciphertext blobs are base64 and the relay never decodes
//! them.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_MIN_VERSION: u32 = 5;
pub const PROTOCOL_MAX_VERSION: u32 = 6;
/// The first protocol whose `publish` takes a `delivery`.
pub const DELIVERY_PROTOCOL_VERSION: u32 = 6;
pub const RELAY_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn select_protocol(client_min: u32, client_max: u32) -> Option<u32> {
    if client_min > client_max {
        return None;
    }
    let minimum = client_min.max(PROTOCOL_MIN_VERSION);
    let maximum = client_max.min(PROTOCOL_MAX_VERSION);
    (minimum <= maximum).then_some(maximum)
}

pub enum ProtocolGate {
    Reply(ServerMsg),
    Proceed(ClientMsg),
}

/// `negotiated` is the session's protocol once `hello` has chosen one.
pub fn gate_protocol_message(message: ClientMsg, negotiated: &mut Option<u32>) -> ProtocolGate {
    match message {
        ClientMsg::Hello {
            min_protocol_version,
            max_protocol_version,
        } if negotiated.is_none() => {
            if let Some(protocol_version) =
                select_protocol(min_protocol_version, max_protocol_version)
            {
                *negotiated = Some(protocol_version);
                ProtocolGate::Reply(ServerMsg::Compatible {
                    protocol_version,
                    relay_version: RELAY_VERSION.into(),
                    min_protocol_version: PROTOCOL_MIN_VERSION,
                    max_protocol_version: PROTOCOL_MAX_VERSION,
                })
            } else {
                ProtocolGate::Reply(ServerMsg::Incompatible {
                    relay_version: RELAY_VERSION.into(),
                    min_protocol_version: PROTOCOL_MIN_VERSION,
                    max_protocol_version: PROTOCOL_MAX_VERSION,
                })
            }
        }
        ClientMsg::Hello { .. } => ProtocolGate::Reply(ServerMsg::Error {
            message: "protocol already negotiated".into(),
            request_id: None,
        }),
        other if negotiated.is_some() => ProtocolGate::Proceed(other),
        _ => ProtocolGate::Reply(ServerMsg::Error {
            message: "protocol negotiation required".into(),
            request_id: None,
        }),
    }
}

/// What the relay does with a protocol 6 `publish` (ADR 0012). Without one,
/// it stores the entry and may push.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// Stored like any entry, but never a push.
    Quiet,
    /// Never stored or pushed: handed to the recipient's open protocol 6
    /// subscribers as a `signal`.
    Live,
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Mandatory first frame: the relay protocol range the client understands,
    /// independent of its app version.
    Hello {
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    /// Deposit ciphertext for `recipient` (hex mailbox address). The sender
    /// is anonymous to the relay; no authentication is required to publish.
    Publish {
        recipient: String,
        ciphertext: String,
        request_id: Option<String>,
        delivery: Option<Delivery>,
    },
    /// Durable encrypted request to a shareable invite inbox.
    InvitePublish {
        recipient: String,
        ciphertext: String,
        request_id: Option<String>,
    },
    /// Begin reading the mailbox for `mailbox` (hex mailbox address). The
    /// relay replies with a `challenge` the client must sign to prove ownership.
    Subscribe { mailbox: String },
    /// Authenticate and read a durable invite inbox.
    InviteSubscribe { mailbox: String },
    /// Prove ownership of the just-subscribed mailbox: the ML-DSA-65 public key
    /// whose address it is (hex) and its signature over
    /// `"pigeon/mailbox-challenge/v1" || nonce` (base64).
    Auth {
        public_key: String,
        signature: String,
    },
    /// Acknowledge an `envelope`, deleting it from the mailbox.
    Ack { id: String },
    /// Register an APNs device token (hex) for content-free wake-up pushes.
    /// Honored only after `Auth`, and only by a relay with a push gateway.
    RegisterPush { token: String },
    /// Remove a previously registered token (opt-out / token rotation).
    UnregisterPush { token: String },
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Confirms the protocol chosen from the advertised overlap.
    Compatible {
        protocol_version: u32,
        relay_version: String,
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    /// Refuses a disjoint range while revealing only the relay's public range.
    Incompatible {
        relay_version: String,
        min_protocol_version: u32,
        max_protocol_version: u32,
    },
    /// A random nonce the client must sign to authenticate (base64).
    Challenge {
        nonce: String,
    },
    /// A stored ciphertext envelope delivered to an authenticated subscriber.
    Envelope {
        id: String,
        ciphertext: String,
        ts: u64,
    },
    /// A `live` publish for an authenticated protocol 6 subscriber. It has no
    /// id: it was never stored and is never acknowledged.
    Signal {
        ciphertext: String,
    },
    /// Confirms a `publish` was stored, or for a `live` publish, handed to
    /// whoever was subscribed (perhaps no one).
    Published {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
    },
    Ok {
        detail: String,
    },
    /// Generic failure (never includes addresses or content).
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
    },
}
