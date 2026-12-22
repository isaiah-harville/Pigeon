// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The events the SDK hands its host, each a copy of a `pigeon-client` event
//! that UniFFI can carry.

use pigeon_client::event;

use super::{Attachment, ContactRef, LinkPreview};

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
        attachments: Vec<Attachment>,
    },
    Sent {
        message_id: String,
    },
    Delivered {
        to: ContactRef,
        message_id: String,
    },
    /// `from` edited their message. Apply it only when `check_message_change`
    /// accepts `from` against the original you recorded.
    MessageEdited {
        from: ContactRef,
        edit_id: String,
        message_id: String,
        text: String,
    },
    MessageDeleted {
        from: ContactRef,
        deletion_id: String,
        message_id: String,
    },
    Read {
        by: ContactRef,
        receipt_id: String,
        message_ids: Vec<String>,
    },
    /// Never history: show it for at most 15 seconds.
    Typing {
        from: ContactRef,
        typing: bool,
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
        attachments: Vec<Attachment>,
    },
    /// `delivered` of the `intended` other members have your message.
    GroupDelivered {
        group_id: String,
        message_id: String,
        delivered: u32,
        intended: u32,
    },
    GroupMessageEdited {
        group_id: String,
        from: String,
        edit_id: String,
        message_id: String,
        text: String,
    },
    GroupMessageDeleted {
        group_id: String,
        from: String,
        deletion_id: String,
        message_id: String,
    },
    GroupRead {
        group_id: String,
        by: String,
        message_ids: Vec<String>,
    },
    GroupTyping {
        group_id: String,
        from: String,
        typing: bool,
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
    Dissolved,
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
                attachments,
            } => Self::Message {
                from: from.into(),
                message_id,
                text,
                request,
                link_preview: link_preview.map(Into::into),
                attachments: attachments.into_iter().map(Into::into).collect(),
            },
            B::Sent { message_id } => Self::Sent { message_id },
            B::Delivered { to, message_id } => Self::Delivered {
                to: to.into(),
                message_id,
            },
            B::MessageEdited {
                from,
                edit_id,
                message_id,
                text,
            } => Self::MessageEdited {
                from: from.into(),
                edit_id,
                message_id,
                text,
            },
            B::MessageDeleted {
                from,
                deletion_id,
                message_id,
            } => Self::MessageDeleted {
                from: from.into(),
                deletion_id,
                message_id,
            },
            B::Read {
                by,
                receipt_id,
                message_ids,
            } => Self::Read {
                by: by.into(),
                receipt_id,
                message_ids,
            },
            B::Typing { from, typing } => Self::Typing {
                from: from.into(),
                typing,
            },
            B::GroupDelivered {
                group_id,
                message_id,
                delivered,
                intended,
            } => Self::GroupDelivered {
                group_id,
                message_id,
                delivered,
                intended,
            },
            B::GroupMessageEdited {
                group_id,
                from,
                edit_id,
                message_id,
                text,
            } => Self::GroupMessageEdited {
                group_id,
                from,
                edit_id,
                message_id,
                text,
            },
            B::GroupMessageDeleted {
                group_id,
                from,
                deletion_id,
                message_id,
            } => Self::GroupMessageDeleted {
                group_id,
                from,
                deletion_id,
                message_id,
            },
            B::GroupRead {
                group_id,
                by,
                message_ids,
            } => Self::GroupRead {
                group_id,
                by,
                message_ids,
            },
            B::GroupTyping {
                group_id,
                from,
                typing,
            } => Self::GroupTyping {
                group_id,
                from,
                typing,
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
                attachments,
            } => Self::GroupMessage {
                group_id,
                from,
                message_id,
                text,
                link_preview: link_preview.map(Into::into),
                attachments: attachments.into_iter().map(Into::into).collect(),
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
            C::Dissolved => Self::Dissolved,
        }
    }
}
