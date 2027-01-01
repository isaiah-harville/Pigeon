// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{DirectoryError, Error as CoreError, PolicyError, wire_proto as proto};

use crate::card;
use crate::history::{HistoryError, HistoryStoreError};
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
    /// A relay URL that is not `ws://` or `wss://` with a host.
    InvalidRelayUrl(String),
    /// An id a host chose for a message or an edit that is not a UUID.
    InvalidMessageId(String),
    /// A stranger's message request was refused because the core's cap on
    /// waiting requests is reached.
    RequestsFull,
    NotAllowed(&'static str),
    /// Approving a device needs the newest list of this user's own devices.
    /// Apply it and approve again.
    DeviceListTooOld,
    /// The state was exported to another device, so nothing here may change it.
    Exported,
    Group(GroupError),
    Invite(InviteError),
    /// The history the client keeps could not be read or written.
    History(HistoryError),
    /// A host named an empty, oversized, or unprintable directory or account.
    InvalidAttestation {
        field: &'static str,
        max_bytes: usize,
    },
}

impl ClientError {
    /// Whether the host's key store could not be read, as on a locked device.
    /// Nothing the call would have used up was used, so the same call works
    /// once the keys are readable.
    pub fn needs_keys(&self) -> bool {
        matches!(
            self,
            Self::Core(CoreError::Identity(_))
                | Self::Vault(VaultError::KeysUnavailable)
                | Self::History(HistoryError::Store(HistoryStoreError::KeysUnavailable))
        )
    }

    /// Whether a relay frame refused with this error may be deleted from the
    /// relay. A full request inbox gives the same answer on every redelivery,
    /// and so does a group that refuses what the frame asks.
    pub fn disposition(&self) -> Disposition {
        match self {
            Self::Core(error) => route::failure_disposition(error),
            Self::RequestsFull => Disposition::Consumed,
            Self::Group(GroupError::Busy | GroupError::Held) => Disposition::Retry,
            Self::Group(_) => Disposition::Consumed,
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
            Self::InvalidRelayUrl(url) => write!(
                f,
                "\"{url}\" is not a relay URL; one starts with wss:// or ws:// and names a host"
            ),
            Self::InvalidMessageId(id) => write!(
                f,
                "\"{id}\" is not a message id; use a UUID such as 6F9619FF-8B86-4D01-B42D-00CF4FC964FF"
            ),
            Self::RequestsFull => f.write_str(
                "a message request was refused because too many requests are waiting; \
                 accept, decline, or block some to make room",
            ),
            Self::NotAllowed(why) => f.write_str(why),
            Self::DeviceListTooOld => f.write_str(
                "your own device list may have changed; fetch it, apply it, and approve again",
            ),
            Self::Exported => f.write_str(
                "this client's state was exported to another device; cancel the export to go on here",
            ),
            Self::Group(error) => write!(f, "{error}"),
            Self::Invite(error) => write!(f, "{error}"),
            Self::History(error) => write!(f, "{error}"),
            Self::InvalidAttestation { field, max_bytes } => write!(
                f,
                "{}",
                DirectoryError::InvalidName {
                    field,
                    max_bytes: *max_bytes
                }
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

impl From<HistoryError> for ClientError {
    fn from(error: HistoryError) -> Self {
        Self::History(error)
    }
}

impl From<CoreError> for ClientError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::ResourceLimit(REQUEST_CAP) => Self::RequestsFull,
            CoreError::GroupPolicy(PolicyError::InvalidName) => {
                Self::Group(GroupError::InvalidName)
            }
            CoreError::GroupPolicy(PolicyError::InvalidRelay) => {
                Self::Group(GroupError::InvalidRelay)
            }
            CoreError::GroupPolicy(PolicyError::InvalidRoster) => {
                Self::Group(GroupError::RosterRefused)
            }
            CoreError::GroupPolicy(PolicyError::Unauthorized) => {
                Self::Group(GroupError::NotPermitted)
            }
            CoreError::GroupPolicy(PolicyError::Terminal) => Self::Group(GroupError::Inactive),
            CoreError::GroupBusy(_) => Self::Group(GroupError::Busy),
            CoreError::GroupHeld => Self::Group(GroupError::Held),
            CoreError::Directory(DirectoryError::InvalidName { field, max_bytes }) => {
                Self::InvalidAttestation { field, max_bytes }
            }
            error => Self::Core(error),
        }
    }
}

/// A group request the client or the core refused.
#[derive(Debug, PartialEq, Eq)]
pub enum GroupError {
    InvalidName,
    InvalidRelay,
    /// A group holds at most `max` members, its creator included.
    TooManyMembers {
        max: usize,
    },
    /// The contact is listed twice.
    DuplicateMember(String),
    /// The contact is already in the group.
    AlreadyMember(String),
    /// The group's policy refused the roster change.
    RosterRefused,
    /// Only a mutual contact can join a group; the name says who is not one.
    NotAContact(String),
    /// The contact's chat has not opened yet, so nothing can reach them.
    NoChat(String),
    /// No group with this id (hex) is on this device.
    UnknownGroup(String),
    /// The member id (hex) is not in the group.
    UnknownMember(String),
    /// A group message id is 32 lowercase hex digits.
    InvalidMessageId(String),
    /// The relay a group would move to has another coordinator key.
    OtherCoordinator,
    /// This user's role in the group does not allow the change.
    NotPermitted,
    /// The group is dissolved or was upgraded to a new one, or this user is no
    /// longer in it. See [`Client::group_upgrade`](super::Client::group_upgrade).
    Inactive,
    /// Another change this device made to the group waits for the relay
    /// coordinator to order it.
    Busy,
    /// The group waits at a change this device cannot check. See
    /// [`Group::held`](super::Group::held).
    Held,
    /// Leaving needs another admin to commit the departure.
    NoOtherAdmin,
}

impl std::fmt::Display for GroupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName => f.write_str(
                "a group name is 1 to 64 characters (at most 256 bytes) in Unicode NFC, with \
                 single spaces, no leading or trailing space, and no control characters",
            ),
            Self::InvalidRelay => f.write_str(
                "the group relay URL must start with wss:// or https:// and be at most 2048 bytes",
            ),
            Self::TooManyMembers { max } => {
                write!(f, "a group holds at most {max} members, you included")
            }
            Self::DuplicateMember(name) => write!(f, "{name} is listed twice"),
            Self::AlreadyMember(name) => write!(f, "{name} is already in this group"),
            Self::RosterRefused => {
                f.write_str("the group's policy does not allow that membership change")
            }
            Self::NotAContact(name) => write!(
                f,
                "{name} is not a contact yet; only accepted contacts can join a group"
            ),
            Self::NoChat(name) => write!(
                f,
                "the chat with {name} has not opened yet; wait for their first message"
            ),
            Self::UnknownGroup(id) => write!(f, "no group on this device has id {id}"),
            Self::UnknownMember(id) => write!(f, "{id} is not a member of this group"),
            Self::InvalidMessageId(id) => write!(
                f,
                "\"{id}\" is not a group message id; use the one its event or your send gave you"
            ),
            Self::OtherCoordinator => f.write_str(
                "that is a different relay, which cannot continue this group; recover the group \
                 there instead",
            ),
            Self::NotPermitted => f.write_str("your role in this group does not allow that change"),
            Self::Inactive => f.write_str(
                "this group is dissolved or was upgraded to a new one, or you are no longer in it",
            ),
            Self::Busy => f.write_str(
                "your previous change to this group is still being ordered; try again after its \
                 GroupChanged event",
            ),
            Self::Held => f.write_str(
                "this group waits at a change signed with a directory key this app has not pinned; \
                 pin the key or refuse the change",
            ),
            Self::NoOtherAdmin => f.write_str(
                "leaving needs another admin to commit it; promote a member to admin first, or \
                 dissolve the group",
            ),
        }
    }
}

impl From<GroupError> for ClientError {
    fn from(error: GroupError) -> Self {
        Self::Group(error)
    }
}

/// An invite link request the client or the core refused.
#[derive(Debug, PartialEq, Eq)]
pub enum InviteError {
    /// The text is not a Pigeon group invite link.
    InvalidLink,
    /// The link's expiry has passed.
    Expired,
    /// This device holds no live invite for the link: it was revoked, or it
    /// expired, or another device made it.
    UnknownInvite,
    /// No request to join with this id (hex) waits on the invite.
    UnknownRequest(String),
    /// The request was already answered.
    AlreadyDecided,
    /// This device is already in the group the link is for.
    AlreadyMember,
    /// This device already asked to join with this link.
    AlreadyAsked,
    /// An invite lasts at most `max_days` days from now.
    InvalidExpiry { max_days: i64 },
    /// The core's cap on live invites or on joins in progress is reached.
    TooMany(&'static str),
}

impl std::fmt::Display for InviteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidLink => f.write_str(
                "that is not a Pigeon group invite link; one starts with \
                 https://pigeonwire.app/group#ticket=",
            ),
            Self::Expired => {
                f.write_str("this invite link has expired; ask a group admin for a new one")
            }
            Self::UnknownInvite => f.write_str(
                "this device has no live invite for that link; it was revoked or has expired",
            ),
            Self::UnknownRequest(id) => write!(f, "no request to join has id {id}"),
            Self::AlreadyDecided => f.write_str("that request to join was already answered"),
            Self::AlreadyMember => f.write_str("you are already in this group"),
            Self::AlreadyAsked => {
                f.write_str("you already asked to join with this link; wait for an admin to answer")
            }
            Self::InvalidExpiry { max_days } => write!(
                f,
                "an invite must expire after now and within {max_days} days"
            ),
            Self::TooMany(what) => write!(
                f,
                "too many {what}; revoke an invite or wait for a join to finish"
            ),
        }
    }
}

impl From<InviteError> for ClientError {
    fn from(error: InviteError) -> Self {
        Self::Invite(error)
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
    /// The relay `publish` request id: a digest of what the relay stores, never
    /// the core item id ([`route::relay_request_id`]).
    pub request_id: String,
    pub relay_url: String,
    pub recipient: [u8; 32],
    /// The relay `ciphertext` field: a one-hop mesh packet around the session
    /// envelope, base64-encoded, exactly as the iOS app deposits it.
    pub frame: String,
    /// What the relay may do with it: [`route::relay_delivery`] decides how
    /// each relay connection carries it.
    pub delivery: proto::OutboundDelivery,
    /// The contact has a preferred relay and this is another of theirs, used
    /// when that one does not take the item.
    pub fallback: bool,
    /// It goes to another device of this user's, so it travels apart from the
    /// other deposits: a relay that saw both together would learn which
    /// mailboxes are one person's.
    pub to_own_device: bool,
    /// It tells a device that it was just linked, so it does not wait as copies
    /// for the user's own devices do: the user may close the app.
    pub at_once: bool,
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
