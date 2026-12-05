//! Who may edit or delete a message, and until when (ADR 0012).

use crate::wire::MAX_GROUP_ACKNOWLEDGEMENT_BATCH;

pub const EDIT_WINDOW_MS: u64 = 15 * 60 * 1000;
pub const DELETE_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
pub const MAX_KEPT_EDIT_VERSIONS: usize = 20;
pub const MAX_READ_RECEIPT_IDS: usize = MAX_GROUP_ACKNOWLEDGEMENT_BATCH;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageChange {
    Edit { empty_text: bool },
    Delete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OriginalMessage<'a> {
    pub sender: &'a [u8],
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

pub fn check_message_change(
    _change: MessageChange,
    _original: OriginalMessage<'_>,
    _changer: &[u8],
    _now_ms: u64,
) -> Result<(), MessageChangeRefusal> {
    Ok(())
}
