// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the client hands its host.
//!
//! Delivery is at least once. [`Client::next_event`](crate::client::Client::next_event)
//! returns the oldest event the host has not acknowledged, and returns it again
//! until [`Client::ack`](crate::client::Client::ack) is called with its id. The
//! client acknowledges the event to the core, and sends any delivery receipt,
//! only after that. A host that crashes between recording an event and
//! acknowledging it gets the same event, with the same id, after it reopens,
//! so a host records an event durably and deduplicates by `id`.

mod person;

use pigeon_core::{MAX_LINK_PREVIEW_DESCRIPTION_BYTES, MAX_LINK_PREVIEW_TEXT_BYTES};
use serde::{Deserialize, Serialize};

use crate::attachment::Attachment;
use crate::directory::Contact;
pub use person::{
    DeviceChange, GroupDeviceChange, HistoryDirection, HistoryTransfer, OwnAction, PersonEvent,
};

/// The contact an event is about, as the directory knew it when the event was
/// read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredContactRef")]
pub struct ContactRef {
    /// Hex of the member id of the device this is about.
    pub member_id: String,
    pub name: String,
    /// The key a host files the conversation under. It is the member id, or
    /// the hex person id once the contact proved to be a device of an account,
    /// so it is the same for all of a person's devices.
    pub conversation_id: String,
}

#[derive(Deserialize)]
struct StoredContactRef {
    member_id: String,
    name: String,
    #[serde(default)]
    conversation_id: Option<String>,
}

impl From<StoredContactRef> for ContactRef {
    fn from(stored: StoredContactRef) -> Self {
        Self {
            conversation_id: stored
                .conversation_id
                .unwrap_or_else(|| stored.member_id.clone()),
            member_id: stored.member_id,
            name: stored.name,
        }
    }
}

impl From<&Contact> for ContactRef {
    fn from(contact: &Contact) -> Self {
        Self {
            member_id: contact.member_id.clone(),
            name: contact.name.clone(),
            conversation_id: contact.conversation_id(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Stable across redelivery. Pass it to `ack` once the event is recorded.
    pub id: String,
    pub body: EventBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventBody {
    /// A text. `request` is true when the sender is not a contact yet and the
    /// text is their message request. The text may be empty when the
    /// message has attachments, which [`Attachments::fetch`] gets.
    ///
    /// [`Attachments::fetch`]: crate::attachment::Attachments::fetch
    Message {
        from: ContactRef,
        message_id: String,
        text: String,
        request: bool,
        /// When the sender says they sent it, in Unix milliseconds, and never
        /// later than now.
        sent_at_ms: i64,
        /// The text this one answers, as the sender quoted it.
        reply_quote: Option<String>,
        link_preview: Option<LinkPreview>,
        attachments: Vec<Attachment>,
    },
    /// A relay stored an outbound item. For a message, `message_id` is the id
    /// a `send_*` method returned; other items (receipts, key
    /// material) have ids no host has seen and can be acknowledged without
    /// recording anything.
    Sent { message_id: String },
    /// The recipient's client recorded the message.
    Delivered { to: ContactRef, message_id: String },
    /// `from` replaced the text of their message `message_id`. `from` is the
    /// sender the core authenticated, never a field of the edit. A host
    /// applies it only when [`check`](crate::change::check) accepts `from`
    /// against the original it holds, and ignores it otherwise.
    MessageEdited {
        from: ContactRef,
        edit_id: String,
        message_id: String,
        text: String,
    },
    /// `from` deleted their message `message_id` for everyone. A host checks
    /// it as it checks an edit.
    MessageDeleted {
        from: ContactRef,
        deletion_id: String,
        message_id: String,
    },
    /// The contact displayed these messages this user sent them.
    Read {
        by: ContactRef,
        receipt_id: String,
        message_ids: Vec<String>,
    },
    /// The contact started or stopped typing. A host shows it for at most
    /// [`TYPING_SHOWN_MS`](crate::change::TYPING_SHOWN_MS) and never records
    /// it as history.
    Typing { from: ContactRef, typing: bool },
    /// The contact accepted this user's message request.
    Accepted {
        by: ContactRef,
        acceptance_id: String,
    },
    /// This device is in a new group: it created it (`owner` is this user's
    /// member id) or another member added it. Group and member ids are hex.
    /// Members are named by member id; a host shows a contact's name where
    /// it has one.
    GroupCreated {
        group_id: String,
        name: String,
        owner: String,
    },
    /// A text in a group, from another member or from this user on another
    /// device ([`MemberRef::is_me`]). A text this device sent is not reported
    /// back; `send_group_text` returned its id.
    GroupMessage {
        group_id: String,
        from: MemberRef,
        message_id: String,
        text: String,
        /// The id of the group message this one answers.
        reply_to: Option<String>,
        link_preview: Option<LinkPreview>,
        attachments: Vec<Attachment>,
    },
    /// `delivered` of the `intended` other members have received this device's
    /// text `message_id`. Each event counts everyone so far, and a person with
    /// several devices once.
    GroupDelivered {
        group_id: String,
        message_id: String,
        delivered: u32,
        intended: u32,
    },
    /// Another member edited their group message `message_id`. `from` is
    /// the member MLS authenticated; a host checks it as for
    /// [`EventBody::MessageEdited`], with [`MemberRef::author`] as the changer
    /// and as the sender it kept with the message.
    GroupMessageEdited {
        group_id: String,
        from: MemberRef,
        edit_id: String,
        message_id: String,
        text: String,
    },
    /// Another member deleted their group message `message_id` for everyone.
    GroupMessageDeleted {
        group_id: String,
        from: MemberRef,
        deletion_id: String,
        message_id: String,
    },
    /// Member `by` displayed these group messages, which this user sent from any
    /// device. When `by` is this user on another device, they are any messages,
    /// and no longer unread here. A host counts distinct
    /// [authors](MemberRef::author) for "Read by N".
    GroupRead {
        group_id: String,
        by: MemberRef,
        message_ids: Vec<String>,
    },
    /// Another member started or stopped typing in the group.
    GroupTyping {
        group_id: String,
        from: MemberRef,
        typing: bool,
    },
    /// Another member's reaction to the group message `message_id` is now
    /// `reaction`, or gone when that is `None`.
    GroupReaction {
        group_id: String,
        from: MemberRef,
        message_id: String,
        reaction: Option<String>,
    },
    /// The coordinator ordered a change to the group, made by the member
    /// `by`. A change this device made arrives here too, once it landed.
    /// `person_id` is the person whose membership or role changed, where the
    /// group's members are persons.
    GroupChanged {
        group_id: String,
        by: String,
        person_id: Option<String>,
        change: GroupChange,
    },
    /// The core could not add `member`, an invitee left over from creating a
    /// large group, and dropped them; `reason` is for the creator to read.
    GroupInviteeNotAdded {
        group_id: String,
        member: String,
        reason: String,
    },
    /// The group's order of changes has a problem. A host shows it prominently.
    /// `code` 1 is a coordinator fork, 2 a rejected coordinator entry, and 3 a
    /// relay that no longer has the change that comes next after this device
    /// joined, or a Welcome back into the group that this device had no room to
    /// keep, until the group's owner, on a current client, removes the user and
    /// adds them again. `code` 4 is a message, not shown, that a removed
    /// device sent to a mailbox the group left. `code` 5 is a mailbox the group
    /// left that a removed device closed to the others, so some messages in it
    /// may never have been read. `evidence` is the hash of the receipt or the
    /// message, or the closed mailbox's id, hex.
    GroupSecurityWarning {
        group_id: String,
        code: u32,
        evidence: String,
    },
    /// The contact's reaction to `message_id`, which either side sent, is now
    /// `reaction`, or gone when that is `None`.
    Reaction {
        from: ContactRef,
        message_id: String,
        reaction: Option<String>,
    },
    /// The contact's app says they took a screenshot of the chat. `message_id`
    /// is the notice's own id.
    ScreenshotNotice {
        from: ContactRef,
        message_id: String,
    },
    /// The contact turned the ephemeral chat on or off for both sides. While
    /// it is on, a host keeps the chat's messages out of storage.
    EphemeralChanged { by: ContactRef, enabled: bool },
    /// The contact suggests these relays. A host adds one only when the user
    /// asks. `message_id` is the suggestion's own id.
    RelayRecommendation {
        from: ContactRef,
        message_id: String,
        relay_urls: Vec<String>,
    },
    /// The contact reads these relays now. The client already sends there.
    ContactRelaysChanged {
        contact: ContactRef,
        relay_urls: Vec<String>,
    },
    /// The host's key directory `directory` now maps `account` to a different
    /// member id. `current` is a new, separate contact, vouched by the
    /// directory and nothing more; `previous` and its chat are unchanged. A
    /// host shows this prominently: it is what a server swapping in its own
    /// key looks like, as well as a reinstall.
    DirectoryKeyChanged {
        directory: String,
        account: String,
        previous: ContactRef,
        current: ContactRef,
    },
    /// Someone with an account did something, or this user on another device.
    /// None comes to a client that was told no account and holds no list.
    Person(PersonEvent),
}

/// Who did something in a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRef {
    /// The device that did it, which MLS authenticated.
    pub member_id: String,
    /// The person the device belongs to, by conversation id. `None` in a group
    /// whose members are devices, and until the device list held for the person
    /// names all of their devices in the group.
    pub person_id: Option<String>,
    /// This user did it, on another of their devices.
    pub is_me: bool,
}

impl MemberRef {
    /// Whom to show it as and count it for: the person if known, or else the
    /// device.
    pub fn author(&self) -> &str {
        self.person_id.as_ref().unwrap_or(&self.member_id)
    }
}

/// A preview of a link in a message's text, built by the sender's app and
/// carried inside the encrypted message. The core has checked that `url` is
/// an http or https link the text shows. Neither the client nor a host
/// fetches it to build or check a preview: fetching on receipt would tell the
/// site who got the link and when (ADR 0013).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub site_name: String,
    pub description: String,
}

impl LinkPreview {
    pub(crate) fn from_wire(preview: pigeon_core::wire_proto::LinkPreview) -> Self {
        let line = |text: &str| crate::card::sanitize_message(text).replace(['\n', '\t'], " ");
        Self {
            url: preview.url,
            title: line(&preview.title),
            site_name: line(&preview.site_name),
            description: line(&preview.description),
        }
    }

    /// The preview to send, its texts cut to what the core takes.
    pub(crate) fn to_wire(&self) -> pigeon_core::wire_proto::LinkPreview {
        pigeon_core::wire_proto::LinkPreview {
            url: self.url.clone(),
            title: cut(&self.title, MAX_LINK_PREVIEW_TEXT_BYTES),
            site_name: cut(&self.site_name, MAX_LINK_PREVIEW_TEXT_BYTES),
            description: cut(&self.description, MAX_LINK_PREVIEW_DESCRIPTION_BYTES),
            image_attachment_index: None,
        }
    }
}

fn cut(text: &str, max_bytes: usize) -> String {
    let end = (0..=max_bytes.min(text.len()))
        .rev()
        .find(|end| text.is_char_boundary(*end));
    text[..end.unwrap_or_default()].to_owned()
}

/// What a [`EventBody::GroupChanged`] changed. Member ids are hex.
#[derive(Clone, Debug, PartialEq, Eq)]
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
