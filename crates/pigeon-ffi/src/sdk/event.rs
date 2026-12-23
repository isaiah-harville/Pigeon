// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The events the SDK hands its host, each a copy of a `pigeon-client` event
//! that UniFFI can carry.

use pigeon_client::event;

use super::{Attachment, ContactRef, LinkPreview, MemberRef, PersonEvent};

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
        /// Unix milliseconds by the sender's clock, never later than now.
        sent_at_ms: i64,
        reply_quote: Option<String>,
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
        from: MemberRef,
        message_id: String,
        text: String,
        reply_to: Option<String>,
        link_preview: Option<LinkPreview>,
        attachments: Vec<Attachment>,
    },
    /// `delivered` of the `intended` other members have your message. A person
    /// with several devices counts once.
    GroupDelivered {
        group_id: String,
        message_id: String,
        delivered: u32,
        intended: u32,
    },
    GroupMessageEdited {
        group_id: String,
        from: MemberRef,
        edit_id: String,
        message_id: String,
        text: String,
    },
    GroupMessageDeleted {
        group_id: String,
        from: MemberRef,
        deletion_id: String,
        message_id: String,
    },
    GroupRead {
        group_id: String,
        by: MemberRef,
        message_ids: Vec<String>,
    },
    GroupTyping {
        group_id: String,
        from: MemberRef,
        typing: bool,
    },
    GroupReaction {
        group_id: String,
        from: MemberRef,
        message_id: String,
        reaction: Option<String>,
    },
    GroupChanged {
        group_id: String,
        by: String,
        /// The person whose membership or role changed, where the group's
        /// members are persons.
        person_id: Option<String>,
        change: GroupChange,
    },
    GroupInviteeNotAdded {
        group_id: String,
        member: String,
        reason: String,
    },
    /// The group's order of changes has a problem. Show it prominently. The
    /// codes are:
    /// 1. The relay's coordinator signed two orders.
    /// 2. A change was refused.
    /// 3. This device cannot follow the group until the owner removes the user
    ///    and adds them again.
    /// 4. A removed device sent a message, not shown, to a mailbox the group
    ///    left.
    /// 5. A removed device closed the mailbox the group left. Some messages in
    ///    it may never have been read.
    GroupSecurityWarning {
        group_id: String,
        code: u32,
        evidence: String,
    },
    /// `from`'s reaction to `message_id` is now `reaction`, or gone.
    Reaction {
        from: ContactRef,
        message_id: String,
        reaction: Option<String>,
    },
    ScreenshotNotice {
        from: ContactRef,
        message_id: String,
    },
    /// While `enabled`, keep the chat's messages out of storage.
    EphemeralChanged {
        by: ContactRef,
        enabled: bool,
    },
    /// Add a relay only when the user asks.
    RelayRecommendation {
        from: ContactRef,
        message_id: String,
        relay_urls: Vec<String>,
    },
    /// The contact moved. The client already sends to the new relays.
    ContactRelaysChanged {
        contact: ContactRef,
        relay_urls: Vec<String>,
    },
    DirectoryKeyChanged {
        directory: String,
        account: String,
        previous: ContactRef,
        current: ContactRef,
    },
    /// Only for a client that was told which account it belongs to.
    Person {
        event: PersonEvent,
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
                sent_at_ms,
                reply_quote,
                link_preview,
                attachments,
            } => Self::Message {
                from: from.into(),
                message_id,
                text,
                request,
                sent_at_ms,
                reply_quote,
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
                from: from.into(),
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
                from: from.into(),
                deletion_id,
                message_id,
            },
            B::GroupRead {
                group_id,
                by,
                message_ids,
            } => Self::GroupRead {
                group_id,
                by: by.into(),
                message_ids,
            },
            B::GroupTyping {
                group_id,
                from,
                typing,
            } => Self::GroupTyping {
                group_id,
                from: from.into(),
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
                reply_to,
                link_preview,
                attachments,
            } => Self::GroupMessage {
                group_id,
                from: from.into(),
                message_id,
                text,
                reply_to,
                link_preview: link_preview.map(Into::into),
                attachments: attachments.into_iter().map(Into::into).collect(),
            },
            B::GroupReaction {
                group_id,
                from,
                message_id,
                reaction,
            } => Self::GroupReaction {
                group_id,
                from: from.into(),
                message_id,
                reaction,
            },
            B::GroupChanged {
                group_id,
                by,
                person_id,
                change,
            } => Self::GroupChanged {
                group_id,
                by,
                person_id,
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
            B::Reaction {
                from,
                message_id,
                reaction,
            } => Self::Reaction {
                from: from.into(),
                message_id,
                reaction,
            },
            B::ScreenshotNotice { from, message_id } => Self::ScreenshotNotice {
                from: from.into(),
                message_id,
            },
            B::EphemeralChanged { by, enabled } => Self::EphemeralChanged {
                by: by.into(),
                enabled,
            },
            B::RelayRecommendation {
                from,
                message_id,
                relay_urls,
            } => Self::RelayRecommendation {
                from: from.into(),
                message_id,
                relay_urls,
            },
            B::ContactRelaysChanged {
                contact,
                relay_urls,
            } => Self::ContactRelaysChanged {
                contact: contact.into(),
                relay_urls,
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
            B::Person(event) => Self::Person {
                event: event.into(),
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
