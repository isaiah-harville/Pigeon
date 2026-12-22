// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who may edit or delete a message, for hosts (ADR 0014). The client keeps
//! no history, so a host checks each received edit or deletion against the
//! original it recorded, and uses the same check to decide whether to offer
//! an edit or a delete for its own messages.

pub use pigeon_core::{
    MessageChange, MessageChangeRefusal, DELETE_WINDOW_MS, EDIT_WINDOW_MS, MAX_KEPT_EDIT_VERSIONS,
    MAX_READ_RECEIPT_IDS,
};

/// How long a host shows "typing" after the last typing event, by its own
/// clock.
pub const TYPING_SHOWN_MS: i64 = 15_000;

/// The message a change targets, as the host recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Original<'a> {
    /// Hex member id of the original's sender: the `from` of its `Message`
    /// or `GroupMessage` event, or this user's own member id.
    pub sender: &'a str,
    /// When the host recorded the original, by its own clock: when it was
    /// received, or for this user's own message, when it was sent.
    pub recorded_at_ms: i64,
    pub deleted: bool,
    pub has_attachments: bool,
}

/// Whether `changer`, the hex member id an edit or deletion event names as
/// `from`, may make `change` to `original` at `now_ms`. Pass the event's
/// `from` and nothing else: it is the sender the core authenticated, and no
/// field inside a change names its author.
pub fn check(
    change: MessageChange,
    original: Original<'_>,
    changer: &str,
    now_ms: i64,
) -> Result<(), MessageChangeRefusal> {
    let (Ok(sender), Ok(changer)) = (hex::decode(original.sender), hex::decode(changer)) else {
        return Err(MessageChangeRefusal::NotOriginalSender);
    };
    pigeon_core::check_message_change(
        change,
        pigeon_core::OriginalMessage {
            sender: &sender,
            received_at_ms: u64::try_from(original.recorded_at_ms).unwrap_or(0),
            deleted: original.deleted,
            has_attachments: original.has_attachments,
        },
        &changer,
        u64::try_from(now_ms).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALICE: &str = "aa11";
    const MALLORY: &str = "bb22";

    fn original(sender: &str) -> Original<'_> {
        Original {
            sender,
            recorded_at_ms: 1_000,
            deleted: false,
            has_attachments: false,
        }
    }

    const EDIT: MessageChange = MessageChange::Edit { empty_text: false };

    #[test]
    fn the_original_sender_may_edit_until_the_window_closes() {
        let end = 1_000 + EDIT_WINDOW_MS as i64;
        assert_eq!(check(EDIT, original(ALICE), ALICE, end), Ok(()));
        assert_eq!(
            check(EDIT, original(ALICE), ALICE, end + 1),
            Err(MessageChangeRefusal::WindowClosed)
        );
    }

    #[test]
    fn another_member_may_not_edit_or_delete() {
        for change in [EDIT, MessageChange::Delete] {
            assert_eq!(
                check(change, original(ALICE), MALLORY, 2_000),
                Err(MessageChangeRefusal::NotOriginalSender)
            );
        }
    }

    #[test]
    fn deletes_last_a_day_and_a_deleted_message_stays_deleted() {
        let end = 1_000 + DELETE_WINDOW_MS as i64;
        assert_eq!(
            check(MessageChange::Delete, original(ALICE), ALICE, end),
            Ok(())
        );
        assert_eq!(
            check(MessageChange::Delete, original(ALICE), ALICE, end + 1),
            Err(MessageChangeRefusal::WindowClosed)
        );
        let deleted = Original {
            deleted: true,
            ..original(ALICE)
        };
        assert_eq!(
            check(EDIT, deleted, ALICE, 2_000),
            Err(MessageChangeRefusal::AlreadyDeleted)
        );
    }

    #[test]
    fn an_id_that_is_not_hex_is_never_the_sender() {
        assert_eq!(
            check(EDIT, original("not hex"), "not hex", 2_000),
            Err(MessageChangeRefusal::NotOriginalSender)
        );
    }
}
