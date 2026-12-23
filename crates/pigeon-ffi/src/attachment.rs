// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{
    CHUNK_BYTES, MAX_ATTACHMENTS_PER_MESSAGE, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_POINTERS_BYTES,
    MAX_BLOB_BYTES, MAX_THUMBNAIL_BYTES,
};

/// The attachment limits from `docs/design/attachments.md`, so the host
/// sizes chunks and thumbnails with the core's numbers.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentLimits {
    pub chunk_bytes: u64,
    pub max_blob_bytes: u64,
    pub max_attachment_bytes: u64,
    pub max_attachments_per_message: u32,
    pub max_thumbnail_bytes: u64,
    pub max_pointers_bytes: u64,
}

#[uniffi::export]
pub fn attachment_limits() -> AttachmentLimits {
    AttachmentLimits {
        chunk_bytes: CHUNK_BYTES as u64,
        max_blob_bytes: MAX_BLOB_BYTES as u64,
        max_attachment_bytes: MAX_ATTACHMENT_BYTES,
        max_attachments_per_message: MAX_ATTACHMENTS_PER_MESSAGE as u32,
        max_thumbnail_bytes: MAX_THUMBNAIL_BYTES as u64,
        max_pointers_bytes: MAX_ATTACHMENT_POINTERS_BYTES as u64,
    }
}
