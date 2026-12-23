// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host learns about people who use several devices (ADR 0018).

use super::{ContactRef, LinkPreview};
use crate::attachment::Attachment;
use crate::directory::Account;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PersonEvent {
    /// The conversation filed under `from`, a contact's member id, is now
    /// filed under `to`, the id of the person that contact proved to be a
    /// device of. A host moves what it holds under `from`, adding it to what is
    /// under `to` already, and does nothing when it holds none.
    ConversationRenamed { from: String, to: String },
    /// The person with `account` has other devices than before, by member id.
    /// A host shows it in the conversation: it is what a new phone looks like,
    /// and also a directory that lists a device its owner does not have. The
    /// account can be this user's own.
    DevicesChanged {
        account: Account,
        conversation_id: String,
        change: DeviceChange,
    },
    /// The directory signed two different lists with this version, or the
    /// device `quoted_by` says so. The one held stays. A host shows it
    /// prominently.
    DirectoryConflict {
        account: Account,
        version: u64,
        quoted_by: Option<String>,
    },
    /// The client could use a newer device list of the account. A host fetches
    /// it and calls [`Client::apply_device_list`]. Messages keep going to the
    /// devices on the list held.
    ///
    /// [`Client::apply_device_list`]: crate::client::Client::apply_device_list
    DeviceListWanted { account: Account },
    /// So much waits for the device `to` that its oldest messages were
    /// dropped. The person's other devices get them. Handed over once, until
    /// the device has been told.
    DeviceMissedMessages { to: ContactRef },
    /// This device will never get `count` messages that `from` had for it,
    /// because too many waited there. A host shows the gap in the chat.
    MessagesMissed { from: ContactRef, count: u64 },
    /// This user did this on another of their devices, `device`, in the
    /// conversation with this id. A host records it as this user's own.
    OwnDevice {
        device: String,
        conversation_id: String,
        action: OwnAction,
    },
}

/// Member ids, in hex.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Listed, and called not theirs by an older device of the person.
    pub rejected: Vec<String>,
    /// None of the devices known before is left.
    pub all_replaced: bool,
    /// This user's account no longer lists this device.
    pub this_device_removed: bool,
}

/// What this user did on another of their devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnAction {
    /// They sent a message. Its delivery receipts arrive here as well.
    Message {
        message_id: String,
        text: String,
        sent_at_ms: i64,
        reply_quote: Option<String>,
        link_preview: Option<LinkPreview>,
        attachments: Vec<Attachment>,
    },
    MessageEdited {
        edit_id: String,
        message_id: String,
        text: String,
    },
    MessageDeleted {
        deletion_id: String,
        message_id: String,
    },
    Reaction {
        message_id: String,
        reaction: Option<String>,
    },
    /// They displayed these messages there, so they are not unread here.
    Read {
        message_ids: Vec<String>,
    },
    ScreenshotNotice {
        message_id: String,
    },
    EphemeralChanged {
        enabled: bool,
    },
    RelayRecommendation {
        message_id: String,
        relay_urls: Vec<String>,
    },
    /// They accepted `name`, or added them. The client did the same here.
    Accepted {
        name: String,
    },
    /// They declined a message request. The client did the same here.
    Declined,
    /// They blocked `name`. The client did the same here.
    Blocked {
        name: String,
    },
    /// They lifted a block. The client did the same here.
    Unblocked,
}
