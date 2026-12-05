// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The SDK's records and enums, each a copy of a `pigeon-client` type that
//! UniFFI can carry. Member, group, and request ids are lowercase hex.

use pigeon_client::client;
use pigeon_client::{directory, event, relay};

use super::LinkPreview;

/// Where the client keeps its sealed vault and how it reaches relays.
#[derive(uniffi::Record)]
pub struct MessagingConfig {
    /// A directory only this client uses. It holds the vault: the identity
    /// seeds, the core checkpoint, and the contact directory, each sealed.
    pub storage_dir: String,
    /// Seals the vault, stretched with Argon2id. A host without a user
    /// passphrase stores a random one in its platform key store.
    pub passphrase: String,
    /// A PEM file of extra root certificates for relays behind a private CA,
    /// added to the WebPKI roots, as the CLI's `--relay-ca`.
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
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct BlockedMember {
    pub member_id: String,
    pub name: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct ContactRef {
    pub member_id: String,
    pub name: String,
}

/// An event for the host. Delivery is at least once: record it durably,
/// keyed by `id`, then call `ack(id)`.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub body: EventBody,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum EventBody {
    Message {
        from: ContactRef,
        message_id: String,
        text: String,
        request: bool,
        link_preview: Option<LinkPreview>,
    },
    Sent {
        message_id: String,
    },
    Delivered {
        to: ContactRef,
        message_id: String,
    },
    Accepted {
        by: ContactRef,
        acceptance_id: String,
    },
    GroupCreated {
        group_id: String,
        name: String,
        owner: String,
    },
    GroupMessage {
        group_id: String,
        from: String,
        message_id: String,
        text: String,
        link_preview: Option<LinkPreview>,
    },
    GroupActivity {
        group_id: String,
        from: String,
        activity_id: String,
        text: String,
    },
    GroupChanged {
        group_id: String,
        by: String,
        change: GroupChange,
    },
    GroupInviteeNotAdded {
        group_id: String,
        member: String,
        reason: String,
    },
    GroupSecurityWarning {
        group_id: String,
        code: u32,
        evidence: String,
    },
    Activity {
        from: ContactRef,
        activity_id: String,
        text: String,
    },
    DirectoryKeyChanged {
        directory: String,
        account: String,
        previous: ContactRef,
        current: ContactRef,
    },
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum GroupChange {
    MemberAdded { member: String },
    MemberRemoved { member: String },
    MemberLeft { member: String },
    AdminPromoted { member: String },
    AdminDemoted { member: String },
    Renamed { name: String },
    RelayChanged { relay_url: String },
    MeshChanged { enabled: bool },
    Dissolved,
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
    /// A line about relay connectivity, for people.
    Status { message: String },
}

impl From<relay::Update> for ClientUpdate {
    fn from(update: relay::Update) -> Self {
        match update {
            relay::Update::EventsReady => Self::EventsReady,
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

impl From<directory::Contact> for Contact {
    fn from(contact: directory::Contact) -> Self {
        Self {
            member_id: contact.member_id,
            name: contact.name,
            relays: contact.relays,
            relationship: contact.relationship.into(),
            trust: contact.trust.into(),
        }
    }
}

impl From<directory::Blocked> for BlockedMember {
    fn from(blocked: directory::Blocked) -> Self {
        Self {
            member_id: blocked.member_id,
            name: blocked.name,
        }
    }
}

impl From<event::ContactRef> for ContactRef {
    fn from(contact: event::ContactRef) -> Self {
        Self {
            member_id: contact.member_id,
            name: contact.name,
        }
    }
}

impl From<event::Event> for Event {
    fn from(event: event::Event) -> Self {
        Self {
            id: event.id,
            body: event.body.into(),
        }
    }
}

impl From<event::EventBody> for EventBody {
    fn from(body: event::EventBody) -> Self {
        use event::EventBody as B;
        match body {
            B::Message {
                from,
                message_id,
                text,
                request,
                link_preview,
                ..
            } => Self::Message {
                from: from.into(),
                message_id,
                text,
                request,
                link_preview: link_preview.map(Into::into),
            },
            B::Sent { message_id } => Self::Sent { message_id },
            B::Delivered { to, message_id } => Self::Delivered {
                to: to.into(),
                message_id,
            },
            B::Accepted { by, acceptance_id } => Self::Accepted {
                by: by.into(),
                acceptance_id,
            },
            B::GroupCreated {
                group_id,
                name,
                owner,
            } => Self::GroupCreated {
                group_id,
                name,
                owner,
            },
            B::GroupMessage {
                group_id,
                from,
                message_id,
                text,
                link_preview,
                ..
            } => Self::GroupMessage {
                group_id,
                from,
                message_id,
                text,
                link_preview: link_preview.map(Into::into),
            },
            B::GroupActivity {
                group_id,
                from,
                activity_id,
                text,
            } => Self::GroupActivity {
                group_id,
                from,
                activity_id,
                text,
            },
            B::GroupChanged {
                group_id,
                by,
                change,
            } => Self::GroupChanged {
                group_id,
                by,
                change: change.into(),
            },
            B::GroupInviteeNotAdded {
                group_id,
                member,
                reason,
            } => Self::GroupInviteeNotAdded {
                group_id,
                member,
                reason,
            },
            B::GroupSecurityWarning {
                group_id,
                code,
                evidence,
            } => Self::GroupSecurityWarning {
                group_id,
                code,
                evidence,
            },
            B::Activity {
                from,
                activity_id,
                text,
            } => Self::Activity {
                from: from.into(),
                activity_id,
                text,
            },
            B::DirectoryKeyChanged {
                directory,
                account,
                previous,
                current,
            } => Self::DirectoryKeyChanged {
                directory,
                account,
                previous: previous.into(),
                current: current.into(),
            },
        }
    }
}

impl From<event::GroupChange> for GroupChange {
    fn from(change: event::GroupChange) -> Self {
        use event::GroupChange as C;
        match change {
            C::MemberAdded { member } => Self::MemberAdded { member },
            C::MemberRemoved { member } => Self::MemberRemoved { member },
            C::MemberLeft { member } => Self::MemberLeft { member },
            C::AdminPromoted { member } => Self::AdminPromoted { member },
            C::AdminDemoted { member } => Self::AdminDemoted { member },
            C::Renamed { name } => Self::Renamed { name },
            C::RelayChanged { relay_url } => Self::RelayChanged { relay_url },
            C::MeshChanged { enabled } => Self::MeshChanged { enabled },
            C::Dissolved => Self::Dissolved,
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
