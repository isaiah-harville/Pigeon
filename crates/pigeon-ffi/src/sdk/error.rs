// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::attachment::AttachmentError;
use pigeon_client::client::import::ImportError;
use pigeon_client::client::{ClientError, GroupError, InviteError};
use pigeon_client::history::{HistoryError, HistoryStoreError, RecoveryError};
use pigeon_client::vault::VaultError;
use pigeon_core::{DirectoryError, LinkError};

/// Everything the SDK can fail with. Each carries a message a host can show.
#[derive(Debug, uniffi::Error)]
pub enum MessagingError {
    /// The passphrase or vault key does not open this vault, or a sealed file
    /// was altered.
    WrongPassphrase,
    /// `create` found an identity already in the storage directory.
    AlreadyExists,
    /// `open` found no identity in the storage directory.
    NotInitialized,
    /// Another client holds this storage directory.
    Busy,
    /// `close` ended this client. Open the storage directory again.
    Closed,
    /// The transfer was cancelled.
    Cancelled,
    /// This client's state was exported to another device. `cancel_export`
    /// lets it go on here.
    Exported,
    /// The host's key store could not be read, as on a locked device. Nothing
    /// was used up: call again once the device is unlocked.
    KeysUnavailable,
    /// Reading or writing the vault, a file, or the history store failed. A change may still
    /// have happened: read the state back, or call again with the same `id`.
    Storage { message: String },
    /// No contact, group, invite, or request has this id, or the relay no
    /// longer has this attachment.
    Unknown { message: String },
    /// No pinned directory key signed this device list. The client changed
    /// nothing. An app that was not updated since the directory changed keys
    /// sees this too.
    Untrusted { message: String },
    /// The client already holds a newer device list for the account, so there
    /// is nothing to do.
    Outdated { message: String },
    /// Approving a device needs the newest list of this user's own devices.
    /// Fetch it, apply it, and approve again.
    DeviceListTooOld,
    /// This recovery key opens no backup in the store: it belongs to another
    /// one, or it was replaced or turned off.
    WrongRecoveryKey { message: String },
    /// The input was refused: a malformed recovery key, card, link, URL, name, or attestation.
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
            Self::WrongPassphrase => {
                f.write_str("wrong passphrase or vault key, or tampered vault")
            }
            Self::AlreadyExists => f.write_str(
                "a Pigeon identity already exists in this storage directory; open it instead",
            ),
            Self::NotInitialized => {
                f.write_str("no Pigeon identity in this storage directory; create one first")
            }
            Self::Busy => {
                f.write_str("another Pigeon client is using this storage directory; close it first")
            }
            Self::Cancelled => f.write_str("the transfer was cancelled"),
            Self::Exported => f.write_str(
                "this client's state was exported to another device; cancel the export to go on here",
            ),
            Self::DeviceListTooOld => f.write_str(
                "your own device list may have changed; fetch it, apply it, and approve again",
            ),
            Self::Closed => f.write_str("this Pigeon client was closed; open it again"),
            Self::KeysUnavailable => f.write_str(
                "the host's key store cannot be read now; unlock the device and try again",
            ),
            Self::Storage { message }
            | Self::Unknown { message }
            | Self::Untrusted { message }
            | Self::Outdated { message }
            | Self::WrongRecoveryKey { message }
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
            VaultError::KeysUnavailable => Self::KeysUnavailable,
            VaultError::WrongKeySource
            | VaultError::ImportUnfinished
            | VaultError::NeedsHostIdentity
            | VaultError::HoldsIdentity
            | VaultError::IdentityMismatch => Self::Refused {
                message: error.to_string(),
            },
            other => Self::Storage {
                message: other.to_string(),
            },
        }
    }
}

impl From<ClientError> for MessagingError {
    fn from(error: ClientError) -> Self {
        if error.needs_keys() {
            return Self::KeysUnavailable;
        }
        let message = error.to_string();
        match error {
            ClientError::Vault(error) => error.into(),
            ClientError::Exported => Self::Exported,
            ClientError::DeviceListTooOld => Self::DeviceListTooOld,
            ClientError::UnknownContact(_)
            | ClientError::Group(GroupError::UnknownGroup(_) | GroupError::UnknownMember(_))
            | ClientError::Invite(InviteError::UnknownInvite | InviteError::UnknownRequest(_)) => {
                Self::Unknown { message }
            }
            ClientError::Card(_)
            | ClientError::Ambiguous(_)
            | ClientError::InvalidRelayUrl(_)
            | ClientError::InvalidMessageId(_)
            | ClientError::InvalidAttestation { .. }
            | ClientError::Group(
                GroupError::InvalidName
                | GroupError::InvalidRelay
                | GroupError::InvalidMessageId(_),
            )
            | ClientError::Invite(
                InviteError::InvalidLink | InviteError::Expired | InviteError::InvalidExpiry { .. },
            ) => Self::Invalid { message },
            ClientError::RequestsFull
            | ClientError::NotAllowed(_)
            | ClientError::Group(_)
            | ClientError::Invite(_) => Self::Refused { message },
            ClientError::History(error) => match error {
                HistoryError::NotHeld | HistoryError::MediaMissing => Self::Unknown { message },
                HistoryError::TooLarge => Self::Invalid { message },
                HistoryError::Recovery(error) => match error {
                    RecoveryError::WrongLength { .. }
                    | RecoveryError::WrongCharacter { .. }
                    | RecoveryError::Mistyped
                    | RecoveryError::NotTheNewKey => Self::Invalid { message },
                    RecoveryError::NothingToConfirm | RecoveryError::OtherKeyInUse => {
                        Self::Refused { message }
                    }
                    RecoveryError::NoBackup => Self::Unknown { message },
                    RecoveryError::WrongKey
                    | RecoveryError::Replaced { .. }
                    | RecoveryError::TurnedOff { .. } => Self::WrongRecoveryKey { message },
                    RecoveryError::Damaged => Self::Storage { message },
                },
                HistoryError::OtherOwner
                | HistoryError::Store(
                    HistoryStoreError::Full
                    | HistoryStoreError::SignedOut
                    | HistoryStoreError::Erased,
                ) => Self::Refused { message },
                _ => Self::Storage { message },
            },
            ClientError::Core(pigeon_core::Error::Directory(error)) => match error {
                DirectoryError::Untrusted => Self::Untrusted { message },
                DirectoryError::Older { .. } => Self::Outdated { message },
                DirectoryError::KeyCount
                | DirectoryError::InvalidName { .. }
                | DirectoryError::OtherDirectory
                | DirectoryError::InvalidList(_)
                | DirectoryError::ReservedName
                | DirectoryError::Link(LinkError::Malformed(_) | LinkError::BadSignature)
                | DirectoryError::Conflict { .. } => Self::Invalid { message },
                DirectoryError::NotPinned
                | DirectoryError::NotOwnDevice
                | DirectoryError::AccountAlreadySet
                | DirectoryError::RejectionRefused
                | DirectoryError::NoList
                | DirectoryError::NotAContact
                | DirectoryError::Blocked
                | DirectoryError::NoDevices
                | DirectoryError::Link(_) => Self::Refused { message },
            },
            ClientError::Core(_) => Self::Core { message },
        }
    }
}

impl From<ImportError> for MessagingError {
    fn from(error: ImportError) -> Self {
        let message = error.to_string();
        match error {
            ImportError::Client(error) => error.into(),
            ImportError::Store(_) => Self::Storage { message },
            ImportError::NothingToImport | ImportError::AlreadyImported => {
                Self::Refused { message }
            }
        }
    }
}

impl From<AttachmentError> for MessagingError {
    fn from(error: AttachmentError) -> Self {
        let message = error.to_string();
        match error {
            AttachmentError::Client(error) => error.into(),
            AttachmentError::Invalid | AttachmentError::TooLarge => Self::Invalid { message },
            AttachmentError::NoRelay
            | AttachmentError::UnknownRelay(_)
            | AttachmentError::Refused(_) => Self::Refused { message },
            AttachmentError::Offline(_) | AttachmentError::Corrupt => Self::Relay { message },
            AttachmentError::Missing => Self::Unknown { message },
            AttachmentError::Io(_) => Self::Storage { message },
        }
    }
}
