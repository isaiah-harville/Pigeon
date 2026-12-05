// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::Error as CoreError;

use crate::card;
use crate::route::{self, Disposition};
use crate::vault::VaultError;

/// The core's name for its cap on waiting incoming message requests.
const REQUEST_CAP: &str = "incoming message requests";

#[derive(Debug)]
pub enum ClientError {
    Vault(VaultError),
    Core(CoreError),
    Card(card::CardError),
    UnknownContact(String),
    Ambiguous(String),
    UnknownEvent(String),
    /// A stranger's message request was refused because the core's cap on
    /// waiting requests is reached.
    RequestsFull,
    NotAllowed(&'static str),
    /// A host key directory's attestation named an empty, oversized, or
    /// unprintable directory name or account id.
    InvalidAttestation {
        field: &'static str,
        max_bytes: usize,
    },
}

impl ClientError {
    /// Whether a relay frame refused with this error may be deleted from the
    /// relay. A full request inbox gives the same answer on every redelivery.
    pub fn disposition(&self) -> Disposition {
        match self {
            Self::Core(error) => route::failure_disposition(error),
            Self::RequestsFull => Disposition::Consumed,
            _ => Disposition::Retry,
        }
    }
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
            Self::RequestsFull => f.write_str(
                "a message request was refused because too many requests are waiting; \
                 accept, decline, or block some to make room",
            ),
            Self::NotAllowed(why) => f.write_str(why),
            Self::InvalidAttestation { field, max_bytes } => write!(
                f,
                "the directory's {field} must be 1 to {max_bytes} bytes, with no control \
                 characters, bidi marks, or leading or trailing spaces"
            ),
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
        match error {
            CoreError::ResourceLimit(REQUEST_CAP) => Self::RequestsFull,
            error => Self::Core(error),
        }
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

/// What applying one relay frame did.
#[derive(Debug)]
pub enum Received {
    /// Durably applied; whatever it carried waits in `next_event`.
    Applied,
    /// Not for this mailbox, or unreadable. Nothing was applied.
    Unusable,
    /// The client refused it. [`ClientError::disposition`] says whether the
    /// relay keeps it.
    Refused(ClientError),
}

impl Received {
    pub fn disposition(&self) -> Disposition {
        match self {
            Self::Applied | Self::Unusable => Disposition::Consumed,
            Self::Refused(error) => error.disposition(),
        }
    }
}
