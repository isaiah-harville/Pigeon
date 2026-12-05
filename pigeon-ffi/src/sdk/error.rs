// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::client::{ClientError, GroupError, InviteError};
use pigeon_client::vault::VaultError;

/// Everything the SDK can fail with. Each carries a message a host can show.
#[derive(Debug, uniffi::Error)]
pub enum MessagingError {
    /// The passphrase does not open this vault, or a sealed file was altered.
    WrongPassphrase,
    /// `create` found an identity already in the storage directory.
    AlreadyExists,
    /// `open` found no identity in the storage directory.
    NotInitialized,
    /// Another client holds this storage directory.
    Busy,
    /// Reading or writing the vault failed. The change did not happen.
    Storage { message: String },
    /// No contact, group, invite, or request has this id.
    Unknown { message: String },
    /// The input was refused: a malformed card, link, URL, name, or attestation.
    Invalid { message: String },
    /// The request is not allowed now: a group role, a busy change, a full
    /// request inbox, a blocked member.
    Refused { message: String },
    /// A relay could not be reached or answered wrongly.
    Relay { message: String },
    /// The messaging core failed.
    Core { message: String },
}

impl std::fmt::Display for MessagingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WrongPassphrase => f.write_str("wrong passphrase or tampered vault"),
            Self::AlreadyExists => f.write_str(
                "a Pigeon identity already exists in this storage directory; open it instead",
            ),
            Self::NotInitialized => {
                f.write_str("no Pigeon identity in this storage directory; create one first")
            }
            Self::Busy => {
                f.write_str("another Pigeon client is using this storage directory; close it first")
            }
            Self::Storage { message }
            | Self::Unknown { message }
            | Self::Invalid { message }
            | Self::Refused { message }
            | Self::Relay { message }
            | Self::Core { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for MessagingError {}

impl From<VaultError> for MessagingError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::Unseal => Self::WrongPassphrase,
            VaultError::AlreadyExists => Self::AlreadyExists,
            VaultError::NotInitialized => Self::NotInitialized,
            VaultError::Busy => Self::Busy,
            other => Self::Storage {
                message: other.to_string(),
            },
        }
    }
}

impl From<ClientError> for MessagingError {
    fn from(error: ClientError) -> Self {
        let message = error.to_string();
        match error {
            ClientError::Vault(error) => error.into(),
            ClientError::UnknownContact(_)
            | ClientError::UnknownEvent(_)
            | ClientError::Group(GroupError::UnknownGroup(_) | GroupError::UnknownMember(_))
            | ClientError::Invite(InviteError::UnknownInvite | InviteError::UnknownRequest(_)) => {
                Self::Unknown { message }
            }
            ClientError::Card(_)
            | ClientError::Ambiguous(_)
            | ClientError::InvalidAttestation { .. }
            | ClientError::Group(GroupError::InvalidName | GroupError::InvalidRelay)
            | ClientError::Invite(
                InviteError::InvalidLink | InviteError::Expired | InviteError::InvalidExpiry { .. },
            ) => Self::Invalid { message },
            ClientError::RequestsFull
            | ClientError::NotAllowed(_)
            | ClientError::Group(_)
            | ClientError::Invite(_) => Self::Refused { message },
            ClientError::Core(_) => Self::Core { message },
        }
    }
}
