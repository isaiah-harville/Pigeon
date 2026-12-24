// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host learns about people who use several devices.

use pigeon_client::event;

use super::{Attachment, ContactRef, LinkPreview};

/// An account of the host's own directory.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct DirectoryAccount {
    pub directory: String,
    pub account: String,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum PersonEvent {
    /// File what you hold under `from`, a member id, under `to`, the id of the
    /// person that contact proved to be a device of. Do nothing when you hold
    /// none.
    ConversationRenamed { from: String, to: String },
    /// Show it in the conversation. The lists hold member ids. `rejected` are
    /// devices an older device of the person calls not theirs. For someone who
    /// linked their devices, the directory in `account` is
    /// `linked-devices.pigeon`.
    DevicesChanged {
        account: DirectoryAccount,
        conversation_id: String,
        added: Vec<String>,
        removed: Vec<String>,
        rejected: Vec<String>,
        all_replaced: bool,
        this_device_removed: bool,
    },
    /// Your directory signed two different lists with this version, or the
    /// device `quoted_by` says so. Show it prominently.
    DirectoryConflict {
        account: DirectoryAccount,
        version: u64,
        quoted_by: Option<String>,
    },
    /// Fetch the account's device list from your directory.
    DeviceListWanted { account: DirectoryAccount },
    /// The oldest messages that waited for this device were dropped. The
    /// person's other devices get them.
    DeviceMissedMessages { to: ContactRef },
    /// This device will never get `count` messages of `from`'s. Show the gap.
    MessagesMissed { from: ContactRef, count: u64 },
    /// This user did this on another of their devices, `device`. Record it as
    /// theirs, in the conversation with this id.
    OwnDevice {
        device: String,
        conversation_id: String,
        action: OwnAction,
    },
    /// A device of `person_id`, who can be this user, came to the group or left
    /// it, and the person is still a member. Show it in the group.
    GroupDeviceChanged {
        group_id: String,
        person_id: String,
        device: String,
        change: GroupDeviceChange,
        by: String,
    },
    /// The group waits at a change whose device list was signed with a directory
    /// key you did not pin. `signer` names the key.
    GroupHeld {
        group_id: String,
        account: DirectoryAccount,
        signer: String,
    },
    /// The group is full, so this device of the person's stays out.
    GroupDeviceNotAdded {
        group_id: String,
        person_id: String,
        device: String,
    },
    /// A newer device of this user's asks for old messages. Show the prompt from
    /// `pending_approvals`, with the device's name and code. This event and the
    /// next three come only when the client keeps history.
    HistoryApprovalWanted { device: String },
    /// Take the prompt for this device away: the user answered on another of
    /// their devices, or the device left the list.
    HistoryApprovalClosed { device: String },
    /// This device's code for the older device `device` is there. Show what
    /// `history_codes` returns.
    HistoryCodeReady { device: String },
    /// Old messages moved. Show the last one of these; there is nothing to
    /// record.
    HistoryTransferred { transfer: HistoryTransfer },
}

/// How far old messages have come between this device and another of this
/// user's.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct HistoryTransfer {
    /// The other device's member id.
    pub device: String,
    pub direction: HistoryDirection,
    /// Messages that arrived so far. The total is not known.
    pub messages: u64,
    pub is_finished: bool,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDirection {
    Sending,
    Receiving,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupDeviceChange {
    Joined,
    /// The person's device list names it no more.
    Removed,
    /// An older device of the person called it not theirs.
    Rejected,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum OwnAction {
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
    /// The client already did the same here, as for the next three.
    Accepted {
        name: String,
    },
    Declined,
    Blocked {
        name: String,
    },
    Unblocked,
}

impl From<pigeon_client::directory::Account> for DirectoryAccount {
    fn from(account: pigeon_client::directory::Account) -> Self {
        Self {
            directory: account.directory,
            account: account.account,
        }
    }
}

impl From<event::HistoryTransfer> for HistoryTransfer {
    fn from(transfer: event::HistoryTransfer) -> Self {
        Self {
            device: transfer.device,
            direction: match transfer.direction {
                event::HistoryDirection::Sending => HistoryDirection::Sending,
                event::HistoryDirection::Receiving => HistoryDirection::Receiving,
            },
            messages: transfer.messages,
            is_finished: transfer.is_finished,
        }
    }
}

impl From<event::PersonEvent> for PersonEvent {
    fn from(event: event::PersonEvent) -> Self {
        use event::PersonEvent as P;
        match event {
            P::ConversationRenamed { from, to } => Self::ConversationRenamed { from, to },
            P::DevicesChanged {
                account,
                conversation_id,
                change,
            } => Self::DevicesChanged {
                account: account.into(),
                conversation_id,
                added: change.added,
                removed: change.removed,
                rejected: change.rejected,
                all_replaced: change.all_replaced,
                this_device_removed: change.this_device_removed,
            },
            P::DirectoryConflict {
                account,
                version,
                quoted_by,
            } => Self::DirectoryConflict {
                account: account.into(),
                version,
                quoted_by,
            },
            P::DeviceListWanted { account } => Self::DeviceListWanted {
                account: account.into(),
            },
            P::DeviceMissedMessages { to } => Self::DeviceMissedMessages { to: to.into() },
            P::MessagesMissed { from, count } => Self::MessagesMissed {
                from: from.into(),
                count,
            },
            P::OwnDevice {
                device,
                conversation_id,
                action,
            } => Self::OwnDevice {
                device,
                conversation_id,
                action: action.into(),
            },
            P::GroupDeviceChanged {
                group_id,
                person_id,
                device,
                change,
                by,
            } => Self::GroupDeviceChanged {
                group_id,
                person_id,
                device,
                change: match change {
                    event::GroupDeviceChange::Joined => GroupDeviceChange::Joined,
                    event::GroupDeviceChange::Removed => GroupDeviceChange::Removed,
                    event::GroupDeviceChange::Rejected => GroupDeviceChange::Rejected,
                },
                by,
            },
            P::GroupHeld {
                group_id,
                account,
                signer,
            } => Self::GroupHeld {
                group_id,
                account: account.into(),
                signer,
            },
            P::GroupDeviceNotAdded {
                group_id,
                person_id,
                device,
            } => Self::GroupDeviceNotAdded {
                group_id,
                person_id,
                device,
            },
            P::HistoryApprovalWanted { device } => Self::HistoryApprovalWanted { device },
            P::HistoryApprovalClosed { device } => Self::HistoryApprovalClosed { device },
            P::HistoryCodeReady { device } => Self::HistoryCodeReady { device },
            P::HistoryTransferred(transfer) => Self::HistoryTransferred {
                transfer: transfer.into(),
            },
        }
    }
}

impl From<event::OwnAction> for OwnAction {
    fn from(action: event::OwnAction) -> Self {
        use event::OwnAction as A;
        match action {
            A::Message {
                message_id,
                text,
                sent_at_ms,
                reply_quote,
                link_preview,
                attachments,
            } => Self::Message {
                message_id,
                text,
                sent_at_ms,
                reply_quote,
                link_preview: link_preview.map(Into::into),
                attachments: attachments.into_iter().map(Into::into).collect(),
            },
            A::MessageEdited {
                edit_id,
                message_id,
                text,
            } => Self::MessageEdited {
                edit_id,
                message_id,
                text,
            },
            A::MessageDeleted {
                deletion_id,
                message_id,
            } => Self::MessageDeleted {
                deletion_id,
                message_id,
            },
            A::Reaction {
                message_id,
                reaction,
            } => Self::Reaction {
                message_id,
                reaction,
            },
            A::Read { message_ids } => Self::Read { message_ids },
            A::ScreenshotNotice { message_id } => Self::ScreenshotNotice { message_id },
            A::EphemeralChanged { enabled } => Self::EphemeralChanged { enabled },
            A::RelayRecommendation {
                message_id,
                relay_urls,
            } => Self::RelayRecommendation {
                message_id,
                relay_urls,
            },
            A::Accepted { name } => Self::Accepted { name },
            A::Declined => Self::Declined,
            A::Blocked { name } => Self::Blocked { name },
            A::Unblocked => Self::Unblocked,
        }
    }
}
