// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::Error as CoreError;

use crate::card;
use crate::vault::VaultError;

#[derive(Debug)]
pub enum ClientError {
    Vault(VaultError),
    Core(CoreError),
    Card(card::CardError),
    UnknownContact(String),
    Ambiguous(String),
    UnknownEvent(String),
    NotAllowed(&'static str),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vault(error) => write!(f, "{error}"),
            Self::Core(error) => write!(f, "{error}"),
            Self::Card(error) => write!(f, "{error}"),
            Self::UnknownContact(name) => write!(f, "no contact matches \"{name}\""),
            Self::Ambiguous(name) => write!(f, "\"{name}\" matches more than one contact"),
            Self::UnknownEvent(id) => write!(
                f,
                "no pending event has id \"{id}\"; acknowledge only ids that next_event returned"
            ),
            Self::NotAllowed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<VaultError> for ClientError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

impl From<CoreError> for ClientError {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

impl From<card::CardError> for ClientError {
    fn from(error: card::CardError) -> Self {
        Self::Card(error)
    }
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
