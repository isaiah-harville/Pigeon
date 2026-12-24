// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One person who uses several devices (ADR 0018).
//!
//! Every device keeps its own root key. A host's directory states which
//! devices an account has in a signed [`DeviceList`], and [`Person`] is what
//! this client makes of the lists, of what the devices say about themselves,
//! and of the devices the person's other devices rejected.

mod account;
mod evidence;
mod linked;
mod list;
mod person;
mod seniority;

use core::fmt;

pub(crate) use account::MAX_ACCOUNT_BYTES;
pub use account::{AccountName, PersonId, rewrites_display};
pub use evidence::DeviceEvidence;
pub(crate) use linked::{
    DeviceGraph, LINKED_DIRECTORY, LinkedDevices, MAX_REMOVED, NewLink, Word, consent_transcript,
    link_transcript, person_named_by, remember_spoken, remember_spoken_in_group, spoken_transcript,
};
pub use linked::{LinkError, SpokenDevices};
pub use list::{DeviceList, GroupList, HeldList, ListedDevice, PinnedDirectory, SignedDeviceList};
pub(crate) use list::{MAX_DEVICE_LIST_BYTES, SignerId};
pub(crate) use person::ListedPerson;
pub use person::Person;
pub(crate) use seniority::{MAX_REMEMBERED_DEVICES, Seniority};

/// Why a directory's statement, or one about a person's devices, was refused.
/// Nothing this client holds changes when one is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryError {
    /// The host pinned no directory key, so no list can be checked.
    NotPinned,
    /// A directory is pinned with one signing key, or two while it moves from
    /// one to the next.
    KeyCount,
    /// A directory name or account id that is empty, too long, or not plain
    /// text.
    InvalidName {
        field: &'static str,
        max_bytes: usize,
    },
    /// No pinned key made the list's signature.
    Untrusted,
    /// A pinned key signed the list for a directory of another name.
    OtherDirectory,
    /// The directory signed a list that breaks the format; the text says how.
    InvalidList(&'static str),
    /// The list is older than the one held for the account.
    Older { held: u64, offered: u64 },
    /// Another list with this version is already held for the account. The
    /// directory signed two, so one of them was not meant for this client.
    Conflict { version: u64 },
    /// This device already belongs to another account.
    AccountAlreadySet,
    /// The rejection names a device its sender may not reject.
    RejectionRefused,
    /// No list is held for the account.
    NoList,
    /// The user has not added this person.
    NotAContact,
    /// The user blocked this person.
    Blocked,
    /// The list names no device that could receive anything.
    NoDevices,
    /// The device is not one of this user's own.
    NotOwnDevice,
    /// The name belongs to people whose devices vouch for each other. No
    /// directory may use it.
    ReservedName,
    /// A device could not be linked or removed, or said something about its
    /// person's devices that does not hold.
    Link(LinkError),
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPinned => {
                f.write_str("pin the directory's name and public key before using device lists")
            }
            Self::KeyCount => f.write_str("pin one directory key, or two different ones"),
            Self::InvalidName { field, max_bytes } => write!(
                f,
                "the {field} must be 1 to {max_bytes} bytes, with no control characters, bidi \
                 marks, or leading or trailing spaces"
            ),
            Self::Untrusted => f.write_str("no pinned directory key signed this device list"),
            Self::OtherDirectory => {
                f.write_str("this device list is for a directory other than the pinned one")
            }
            Self::InvalidList(why) => write!(f, "invalid device list: {why}"),
            Self::Older { held, offered } => write!(
                f,
                "this device list is version {offered}, older than version {held}, which is held"
            ),
            Self::Conflict { version } => write!(
                f,
                "the directory signed two different device lists with version {version}; raise \
                 the version with every change"
            ),
            Self::AccountAlreadySet => f.write_str(
                "this device already belongs to another account; create a new identity for this one",
            ),
            Self::RejectionRefused => {
                f.write_str("only an older device of the same person can reject a device")
            }
            Self::NoList => {
                f.write_str("apply the account's device list before using it as a contact")
            }
            Self::NotAContact => f.write_str("add this person before writing to them"),
            Self::Blocked => f.write_str("this person is blocked; unblock them first"),
            Self::NoDevices => f.write_str("this person has no device to send to"),
            Self::NotOwnDevice => f.write_str(
                "this device is not one of the account's own; apply the newest device list",
            ),
            Self::ReservedName => f.write_str(
                "this directory name is reserved for devices linked without a directory; use \
                 another name",
            ),
            Self::Link(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for DirectoryError {}
