// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{Error as CoreError, MemberId};
use serde::{Deserialize, Serialize};

use crate::card;
use crate::vault::VaultError;

#[derive(Debug)]
pub enum EngineError {
    Vault(VaultError),
    Core(CoreError),
    Card(card::CardError),
    UnknownContact(String),
    Ambiguous(String),
    NotAllowed(&'static str),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vault(error) => write!(f, "{error}"),
            Self::Core(error) => write!(f, "{error}"),
            Self::Card(error) => write!(f, "{error}"),
            Self::UnknownContact(name) => write!(f, "no contact matches \"{name}\""),
            Self::Ambiguous(name) => write!(f, "\"{name}\" matches more than one contact"),
            Self::NotAllowed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<VaultError> for EngineError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

impl From<CoreError> for EngineError {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

impl From<card::CardError> for EngineError {
    fn from(error: card::CardError) -> Self {
        Self::Card(error)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Relationship {
    Contact,
    OutgoingRequest,
    IncomingRequest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Contact {
    /// Hex of the contact's 48-byte member id.
    pub member_id: String,
    pub name: String,
    pub relays: Vec<String>,
    pub relationship: Relationship,
    #[serde(default)]
    pub verified: bool,
}

impl Contact {
    pub fn member(&self) -> Result<MemberId, CoreError> {
        MemberId::from_bytes(&hex::decode(&self.member_id).unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Delivered,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub mine: bool,
    pub text: String,
    pub at_ms: i64,
    #[serde(default)]
    pub delivery: Option<Delivery>,
    #[serde(default)]
    pub system: bool,
}

impl HistoryEntry {
    pub(super) fn message(
        id: String,
        mine: bool,
        text: String,
        at_ms: i64,
        delivery: Option<Delivery>,
    ) -> Self {
        Self {
            id,
            mine,
            text,
            at_ms,
            delivery,
            system: false,
        }
    }

    pub(super) fn system(id: String, mine: bool, text: String) -> Self {
        Self {
            id,
            mine,
            text,
            at_ms: super::now_ms(),
            delivery: None,
            system: true,
        }
    }
}

/// Something the user should see, produced while absorbing core events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Message { from: String, text: String },
    Request { from: String, text: String },
    Delivered { to: String },
    Accepted { by: String },
    System { from: String, text: String },
}

/// How the transport should treat the relay's copy of an inbound envelope.
#[derive(Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Durably applied (or permanently unusable): delete it from the relay.
    Consumed,
    /// A local failure that may clear: keep the relay copy for redelivery.
    Retry,
}

/// A pairwise ciphertext the core wants deposited on a recipient's relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deposit {
    pub item_id: String,
    pub relay_url: String,
    pub recipient: [u8; 32],
    /// The relay `ciphertext` field: a one-hop mesh packet around the session
    /// envelope, base64-encoded, exactly as the iOS app deposits it.
    pub frame: String,
}
