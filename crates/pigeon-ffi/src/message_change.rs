// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! `pigeon_core::check_message_change` for Swift, so the app judges edits and
//! deletes by the same rule as every other client.

use pigeon_core::{MessageChange, MessageChangeRefusal, OriginalMessage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MessageChangeKind {
    Edit { empty_text: bool },
    Delete,
}

/// The message a change targets, as the host holds it. `sender` is in the
/// same form as the changer: a root key in groups, a member id or root key in
/// 1:1 chats. `received_at_ms` is this device's clock when it received the
/// original, or sent it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OriginalMessageView {
    pub sender: Vec<u8>,
    pub received_at_ms: u64,
    pub deleted: bool,
    pub has_attachments: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum MessageChangeVerdict {
    Allowed,
    NotOriginalSender,
    WindowClosed,
    AlreadyDeleted,
    EmptyText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MessageChangeLimits {
    pub edit_window_ms: u64,
    pub delete_window_ms: u64,
    pub max_kept_edit_versions: u32,
    pub max_read_receipt_ids: u32,
}

/// Whether `changer` may make `change` to `original` at `now_ms`.
#[uniffi::export]
pub fn check_message_change(
    change: MessageChangeKind,
    original: OriginalMessageView,
    changer: Vec<u8>,
    now_ms: u64,
) -> MessageChangeVerdict {
    let change = match change {
        MessageChangeKind::Edit { empty_text } => MessageChange::Edit { empty_text },
        MessageChangeKind::Delete => MessageChange::Delete,
    };
    let original = OriginalMessage {
        sender: &original.sender,
        received_at_ms: original.received_at_ms,
        deleted: original.deleted,
        has_attachments: original.has_attachments,
    };
    match pigeon_core::check_message_change(change, original, &changer, now_ms) {
        Ok(()) => MessageChangeVerdict::Allowed,
        Err(MessageChangeRefusal::NotOriginalSender) => MessageChangeVerdict::NotOriginalSender,
        Err(MessageChangeRefusal::WindowClosed) => MessageChangeVerdict::WindowClosed,
        Err(MessageChangeRefusal::AlreadyDeleted) => MessageChangeVerdict::AlreadyDeleted,
        Err(MessageChangeRefusal::EmptyText) => MessageChangeVerdict::EmptyText,
    }
}

#[uniffi::export]
pub fn message_change_limits() -> MessageChangeLimits {
    MessageChangeLimits {
        edit_window_ms: pigeon_core::EDIT_WINDOW_MS,
        delete_window_ms: pigeon_core::DELETE_WINDOW_MS,
        max_kept_edit_versions: pigeon_core::MAX_KEPT_EDIT_VERSIONS as u32,
        max_read_receipt_ids: pigeon_core::MAX_READ_RECEIPT_IDS as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original(sender: &[u8]) -> OriginalMessageView {
        OriginalMessageView {
            sender: sender.to_vec(),
            received_at_ms: 1_000,
            deleted: false,
            has_attachments: false,
        }
    }

    #[test]
    fn the_original_sender_may_edit_inside_the_window() {
        let edit = MessageChangeKind::Edit { empty_text: false };
        let end = 1_000 + message_change_limits().edit_window_ms;
        assert_eq!(
            check_message_change(edit, original(b"a"), b"a".to_vec(), end),
            MessageChangeVerdict::Allowed
        );
        assert_eq!(
            check_message_change(edit, original(b"a"), b"a".to_vec(), end + 1),
            MessageChangeVerdict::WindowClosed
        );
    }

    #[test]
    fn each_refusal_crosses_the_bridge_by_name() {
        let delete = MessageChangeKind::Delete;
        assert_eq!(
            check_message_change(delete, original(b"a"), b"b".to_vec(), 1_000),
            MessageChangeVerdict::NotOriginalSender
        );
        let deleted = OriginalMessageView {
            deleted: true,
            ..original(b"a")
        };
        assert_eq!(
            check_message_change(delete, deleted, b"a".to_vec(), 1_000),
            MessageChangeVerdict::AlreadyDeleted
        );
        assert_eq!(
            check_message_change(
                MessageChangeKind::Edit { empty_text: true },
                original(b"a"),
                b"a".to_vec(),
                1_000
            ),
            MessageChangeVerdict::EmptyText
        );
    }

    #[test]
    fn the_limits_match_the_core() {
        let limits = message_change_limits();
        assert_eq!(limits.delete_window_ms, 24 * 60 * 60 * 1000);
        assert_eq!(limits.max_kept_edit_versions, 20);
        assert_eq!(limits.max_read_receipt_ids, 128);
    }
}
