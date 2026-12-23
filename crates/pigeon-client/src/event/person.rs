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
    /// A device of `person_id` came to a group or left it, and the person is
    /// still a member. A host shows it in the group. The person can be this
    /// user. `by` is the member whose device made the change, or the older
    /// device that rejected this one.
    GroupDeviceChanged {
        group_id: String,
        person_id: String,
        device: String,
        change: GroupDeviceChange,
        by: String,
    },
    /// The group has a change that this device cannot check, because no pinned
    /// key signed the device list of `account` that came with it. Nothing is read
    /// or sent there until the host decides. It pins the key named by `signer`
    /// when that is its directory's next one, and otherwise calls
    /// [`Client::refuse_group_change`]. Raised once. [`Group::held`] says so
    /// for as long as it lasts.
    ///
    /// [`Client::refuse_group_change`]: crate::client::Client::refuse_group_change
    /// [`Group::held`]: crate::client::Group::held
    GroupHeld {
        group_id: String,
        account: Account,
        /// The [key id](pigeon_core::PinnedDirectory::key_id), in hex.
        signer: String,
    },
    /// The group is full, so this device of the person's stays out. Their other
    /// devices keep the group. Raised once for each device.
    GroupDeviceNotAdded {
        group_id: String,
        person_id: String,
        device: String,
    },
    /// A newer device of this user's asks for old messages. A host shows the
    /// prompt of [`Client::pending_approvals`], with the device's name and
    /// code, and sends nothing unless the user approves. Only a host that keeps
    /// history in the client gets this event and the next three.
    ///
    /// [`Client::pending_approvals`]: crate::client::Client::pending_approvals
    HistoryApprovalWanted { device: String },
    /// The prompt for this device is over: the user answered on another of
    /// their devices, or the device left the list. A host takes it away.
    HistoryApprovalClosed { device: String },
    /// This device's code for the older device `device` is there. A host shows
    /// what [`Client::history_codes`] returns.
    ///
    /// [`Client::history_codes`]: crate::client::Client::history_codes
    HistoryCodeReady { device: String },
    /// Old messages moved. An event that was not acknowledged gives way to the
    /// next, so a host shows the last one and needs to record none.
    HistoryTransferred(HistoryTransfer),
}

/// How far old messages have come between this device and another of this
/// user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTransfer {
    /// The other device, by member id.
    pub device: String,
    pub direction: HistoryDirection,
    /// Messages that arrived so far. The total is not known.
    pub messages: u64,
    pub is_finished: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDirection {
    Sending,
    Receiving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupDeviceChange {
    Joined,
    /// The person's list names it no more.
    Removed,
    /// An older device of the person called it not theirs.
    Rejected,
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
