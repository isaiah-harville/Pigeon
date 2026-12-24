// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The SDK's records and enums, each a copy of a `pigeon-client` type that
//! UniFFI can carry. Member, group, and request ids are lowercase hex.

use pigeon_client::client;
use pigeon_client::{directory, event, relay};

use super::DirectoryAccount;

/// Where the client keeps its sealed vault and how it reaches relays.
#[derive(uniffi::Record)]
pub struct MessagingConfig {
    /// A directory only this client uses. It holds the vault: the identity
    /// seeds, the core checkpoint, and the contact directory, each sealed.
    pub storage_dir: String,
    /// Seals the vault, stretched with Argon2id. A host without a user
    /// passphrase stores a random one in its platform key store.
    pub passphrase: String,
    /// A PEM file of extra root certificates for relays behind a private CA.
    /// They are added to the roots the system trusts in the Swift package, and
    /// to the bundled WebPKI roots elsewhere, as the CLI's `--relay-ca`.
    pub relay_ca_file: Option<String>,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum Relationship {
    Contact,
    /// This user sent a message request the contact has not accepted.
    OutgoingRequest,
    /// The contact's message request waits for `accept_request`.
    IncomingRequest,
}

/// Why this user believes a contact's key is theirs (ADR 0008). Show it on
/// every contact.
#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum TrustLevel {
    Unverified,
    DirectoryVouched { directory: String, account: String },
    VerifiedInPerson,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    pub member_id: String,
    pub name: String,
    pub relays: Vec<String>,
    pub relationship: Relationship,
    pub trust: TrustLevel,
    /// The one of `relays` that gets messages first, if the user chose one.
    pub preferred_relay: Option<String>,
    /// The chat has formed on this device. Until then, messages wait for the
    /// contact's app to answer, which can take days.
    pub chat_open: bool,
    /// For an `OutgoingRequest`: the introduction went out, and nothing more
    /// can be sent until the contact accepts.
    pub introduction_sent: bool,
    /// The account this contact proved to be a device of. Contacts with the
    /// same account are one person.
    #[uniffi(default = None)]
    pub account: Option<DirectoryAccount>,
    /// The key to file the conversation under, the same for every device of a
    /// person.
    #[uniffi(default = "")]
    pub conversation_id: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct BlockedMember {
    /// Empty for a person none of whose devices were known.
    pub member_id: String,
    pub name: String,
    /// Set when the block covers every device the account has or will have.
    #[uniffi(default = None)]
    pub account: Option<DirectoryAccount>,
    /// The person id, or `member_id` for a block of one device. It is different
    /// for every block.
    #[uniffi(default = "")]
    pub conversation_id: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ContactRef {
    pub member_id: String,
    pub name: String,
    /// The key to file the conversation under. It is `member_id`, unless the
    /// contact is a device of someone with an account: then it is the same for
    /// all of their devices.
    #[uniffi(default = "")]
    pub conversation_id: String,
}

/// Who did something in a group.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct MemberRef {
    /// The device that did it.
    pub member_id: String,
    /// The person the device belongs to, if this client can confirm it. Show and
    /// count what they do under it, and otherwise under `member_id`.
    pub person_id: Option<String>,
    /// This user did it, on another of their devices.
    pub is_me: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub group_id: String,
    pub name: String,
    pub relay_url: String,
    pub owner: String,
    pub admins: Vec<String>,
    pub members: Vec<String>,
    pub pending_invitees: Vec<String>,
    pub dissolved: bool,
    pub leaving: bool,
    pub change_pending: bool,
    pub epoch: u64,
    pub revision: u64,
    /// Who the members are, when the group's members are persons: then
    /// `members`, `admins`, and `owner` name devices. Empty in a group of
    /// devices.
    #[uniffi(default = [])]
    pub persons: Vec<GroupPerson>,
    /// The change the group waits at. While it does, nothing is read or sent
    /// here.
    #[uniffi(default = None)]
    pub held: Option<HeldChange>,
}

/// One person in a group whose members are persons.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GroupPerson {
    /// Their conversation id, the same for all of their devices.
    pub person_id: String,
    /// Absent for someone with no account of a directory: one device, or several
    /// linked ones.
    pub account: Option<DirectoryAccount>,
    /// The devices of theirs in the group, by member id. Empty for a while
    /// when their only device was replaced.
    pub devices: Vec<String>,
    /// Devices on their list, or linked to theirs, that are not in the group
    /// yet. The client adds them when they answer.
    pub missing: Vec<String>,
    pub is_owner: bool,
    /// Every device of an admin is one.
    pub is_admin: bool,
    /// The device list held for them names every device they have here, or one of
    /// their linked devices said so. Until then only an admin says that these
    /// devices are theirs, and events name no person for them.
    pub is_confirmed: bool,
}

/// The change a group waits at, because no pinned key signed its device list.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct HeldChange {
    pub account: DirectoryAccount,
    /// Names the directory key. `directory_key_id` gives the same for a key you
    /// know, and `refuse_group_change` takes it.
    pub signer: String,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteMode {
    Public,
    Private,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteProgress {
    Pending,
    Approved,
    Declined,
    Expired,
    Full,
    Joined,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub link: String,
    pub group_id: String,
    pub mode: InviteMode,
    pub expires_at_ms: i64,
    pub requests: Vec<JoinRequest>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct JoinRequest {
    pub request_id: String,
    pub member_id: String,
    pub progress: InviteProgress,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct InviteJoin {
    pub link: String,
    pub group_id: String,
    pub progress: InviteProgress,
}

/// What the running client reports while online.
#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum ClientUpdate {
    /// Events may be waiting: drain `next_event` and acknowledge each.
    EventsReady,
    /// Read `relay_states` and `group_relay_states` again.
    ConnectionsChanged,
    /// A line about relay connectivity, for people and logs.
    Status { message: String },
}

impl From<relay::Update> for ClientUpdate {
    fn from(update: relay::Update) -> Self {
        match update {
            relay::Update::EventsReady => Self::EventsReady,
            relay::Update::ConnectionsChanged => Self::ConnectionsChanged,
            relay::Update::Status(message) => Self::Status { message },
        }
    }
}

impl From<directory::Relationship> for Relationship {
    fn from(relationship: directory::Relationship) -> Self {
        match relationship {
            directory::Relationship::Contact => Self::Contact,
            directory::Relationship::OutgoingRequest => Self::OutgoingRequest,
            directory::Relationship::IncomingRequest => Self::IncomingRequest,
        }
    }
}

impl From<directory::TrustLevel> for TrustLevel {
    fn from(trust: directory::TrustLevel) -> Self {
        match trust {
            directory::TrustLevel::Unverified => Self::Unverified,
            directory::TrustLevel::DirectoryVouched { directory, account } => {
                Self::DirectoryVouched { directory, account }
            }
            directory::TrustLevel::VerifiedInPerson => Self::VerifiedInPerson,
        }
    }
}

impl Contact {
    pub(super) fn of(contact: directory::Contact, chat: client::Chat) -> Self {
        Self {
            conversation_id: contact.conversation_id(),
            account: contact.account.map(Into::into),
            member_id: contact.member_id,
            name: contact.name,
            relays: contact.relays,
            relationship: contact.relationship.into(),
            trust: contact.trust.into(),
            preferred_relay: contact.preferred_relay,
            chat_open: chat.open,
            introduction_sent: chat.introduction_sent,
        }
    }
}

impl From<directory::Blocked> for BlockedMember {
    fn from(blocked: directory::Blocked) -> Self {
        Self {
            conversation_id: blocked.conversation_id(),
            member_id: blocked.member_id,
            name: blocked.name,
            account: blocked.account.map(Into::into),
        }
    }
}

impl From<event::ContactRef> for ContactRef {
    fn from(contact: event::ContactRef) -> Self {
        Self {
            member_id: contact.member_id,
            name: contact.name,
            conversation_id: contact.conversation_id,
        }
    }
}

impl From<MemberRef> for event::MemberRef {
    fn from(member: MemberRef) -> Self {
        Self {
            member_id: member.member_id,
            person_id: member.person_id,
            is_me: member.is_me,
        }
    }
}

impl From<event::MemberRef> for MemberRef {
    fn from(member: event::MemberRef) -> Self {
        Self {
            member_id: member.member_id,
            person_id: member.person_id,
            is_me: member.is_me,
        }
    }
}

impl From<client::Group> for Group {
    fn from(group: client::Group) -> Self {
        Self {
            group_id: group.group_id,
            name: group.name,
            relay_url: group.relay_url,
            owner: group.owner,
            admins: group.admins,
            members: group.members,
            pending_invitees: group.pending_invitees,
            dissolved: group.dissolved,
            leaving: group.leaving,
            change_pending: group.change_pending,
            epoch: group.epoch,
            revision: group.revision,
            persons: group.persons.into_iter().map(Into::into).collect(),
            held: group.held.map(|held| HeldChange {
                account: held.account.into(),
                signer: held.signer,
            }),
        }
    }
}

impl From<client::GroupPerson> for GroupPerson {
    fn from(person: client::GroupPerson) -> Self {
        Self {
            person_id: person.person_id,
            account: person.account.map(Into::into),
            devices: person.devices,
            missing: person.missing,
            is_owner: person.is_owner,
            is_admin: person.is_admin,
            is_confirmed: person.is_confirmed,
        }
    }
}

impl From<InviteMode> for client::InviteMode {
    fn from(mode: InviteMode) -> Self {
        match mode {
            InviteMode::Public => Self::Public,
            InviteMode::Private => Self::Private,
        }
    }
}

impl From<client::InviteMode> for InviteMode {
    fn from(mode: client::InviteMode) -> Self {
        match mode {
            client::InviteMode::Public => Self::Public,
            client::InviteMode::Private => Self::Private,
        }
    }
}

impl From<client::InviteProgress> for InviteProgress {
    fn from(progress: client::InviteProgress) -> Self {
        use client::InviteProgress as P;
        match progress {
            P::Pending => Self::Pending,
            P::Approved => Self::Approved,
            P::Declined => Self::Declined,
            P::Expired => Self::Expired,
            P::Full => Self::Full,
            P::Joined => Self::Joined,
        }
    }
}

impl From<client::Invite> for Invite {
    fn from(invite: client::Invite) -> Self {
        Self {
            link: invite.link,
            group_id: invite.group_id,
            mode: invite.mode.into(),
            expires_at_ms: invite.expires_at_ms,
            requests: invite
                .requests
                .into_iter()
                .map(|request| JoinRequest {
                    request_id: request.request_id,
                    member_id: request.member_id,
                    progress: request.progress.into(),
                })
                .collect(),
        }
    }
}

impl From<client::InviteJoin> for InviteJoin {
    fn from(join: client::InviteJoin) -> Self {
        Self {
            link: join.link,
            group_id: join.group_id,
            progress: join.progress.into(),
        }
    }
}
