// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who may edit or delete a message, and until when (ADR 0014). The core
//! keeps no history, so hosts call [`check_message_change`] before applying a
//! received edit or deletion, and to decide whether to offer one.

use crate::wire::MAX_GROUP_ACKNOWLEDGEMENT_BATCH;

pub const EDIT_WINDOW_MS: u64 = 15 * 60 * 1000;
pub const DELETE_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
pub const MAX_KEPT_EDIT_VERSIONS: usize = 20;
pub const MAX_READ_RECEIPT_IDS: usize = MAX_GROUP_ACKNOWLEDGEMENT_BATCH;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageChange {
    /// `empty_text` is whether the new text is empty.
    Edit {
        empty_text: bool,
    },
    Delete,
}

/// The message a change targets, as the host holds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OriginalMessage<'a> {
    /// The authenticated sender, in the same form as the changer passed to
    /// [`check_message_change`]: a root key in groups, a member id or root key
    /// in 1:1 chats.
    pub sender: &'a [u8],
    /// When this device received the original by its own clock, or for a
    /// message it sent, when it sent it.
    pub received_at_ms: u64,
    pub deleted: bool,
    pub has_attachments: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageChangeRefusal {
    NotOriginalSender,
    WindowClosed,
    AlreadyDeleted,
    EmptyText,
}

/// Whether `changer` may make `change` to `original` at `now_ms`. Windows
/// run on this device's clock from when it received the original, and a
/// change exactly at the end of its window is allowed.
pub fn check_message_change(
    change: MessageChange,
    original: OriginalMessage<'_>,
    changer: &[u8],
    now_ms: u64,
) -> Result<(), MessageChangeRefusal> {
    if changer != original.sender {
        return Err(MessageChangeRefusal::NotOriginalSender);
    }
    if original.deleted {
        return Err(MessageChangeRefusal::AlreadyDeleted);
    }
    let window = match change {
        MessageChange::Edit { empty_text } => {
            if empty_text && !original.has_attachments {
                return Err(MessageChangeRefusal::EmptyText);
            }
            EDIT_WINDOW_MS
        }
        MessageChange::Delete => DELETE_WINDOW_MS,
    };
    if now_ms.saturating_sub(original.received_at_ms) > window {
        return Err(MessageChangeRefusal::WindowClosed);
    }
    Ok(())
}
