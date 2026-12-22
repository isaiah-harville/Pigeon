//! Attachments: media sealed in 1 MiB chunks under a fresh AES-256-GCM key,
//! stored as blobs on a relay, and named by an [`AttachmentPointer`] that
//! rides inside MLS. See `docs/design/attachments.md`.

mod chunk;
mod pointer;

use sha2::{Digest, Sha256};

use crate::identity::Signature;

pub use chunk::{AttachmentOpener, AttachmentSealer};
pub use pointer::AttachmentPointer;
pub(crate) use pointer::{check_message_attachments, parse_attachments};

/// Plaintext bytes in every chunk but the last.
pub const CHUNK_BYTES: usize = 1024 * 1024;
pub const AEAD_TAG_BYTES: usize = 16;
/// The largest blob: one full chunk and its AES-GCM tag.
pub const MAX_BLOB_BYTES: usize = CHUNK_BYTES + AEAD_TAG_BYTES;
pub const MAX_ATTACHMENT_CHUNKS: usize = 100;
pub const MAX_ATTACHMENT_BYTES: u64 = (MAX_ATTACHMENT_CHUNKS * CHUNK_BYTES) as u64;
pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 10;
pub const MAX_THUMBNAIL_BYTES: usize = 16 * 1024;
/// The encoded pointers of one message, summed.
pub const MAX_ATTACHMENT_POINTERS_BYTES: usize = 64 * 1024;
pub const MAX_MEDIA_TYPE_BYTES: usize = 127;
pub const MAX_FILE_NAME_BYTES: usize = 255;
pub const ATTACHMENT_KEY_BYTES: usize = 32;
pub const BLOB_LOCATOR_BYTES: usize = 32;
/// The smallest padded last chunk.
const MIN_TAIL_BYTES: usize = 1024;

const BLOB_LOCATOR_DOMAIN: &[u8] = b"pigeon/attachment-blob/v1";
const BLOB_PUT_DOMAIN: &[u8] = b"pigeon/blob-put/v1";

/// `SHA-256("pigeon/attachment-blob/v1" || blob)`: the name a relay stores a
/// blob under and the pointer lists it by.
pub fn blob_locator(blob: &[u8]) -> [u8; BLOB_LOCATOR_BYTES] {
    let mut hasher = Sha256::new();
    hasher.update(BLOB_LOCATOR_DOMAIN);
    hasher.update(blob);
    hasher.finalize().into()
}

/// The bytes a group member's capability key signs to store a blob on the
/// group relay: `"pigeon/blob-put/v1" || coordination_id || capability_id ||
/// locator || u32be(readers)`, with the empty ML-DSA-65 context.
pub fn blob_put_transcript(
    coordination_id: [u8; 32],
    capability_id: [u8; 32],
    locator: [u8; BLOB_LOCATOR_BYTES],
    readers: u32,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(BLOB_PUT_DOMAIN.len() + 100);
    transcript.extend_from_slice(BLOB_PUT_DOMAIN);
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(&capability_id);
    transcript.extend_from_slice(&locator);
    transcript.extend_from_slice(&readers.to_be_bytes());
    transcript
}

/// What a group relay needs to store a blob: the group's coordination id,
/// the uploader's capability id, and the capability key's signature over
/// [`blob_put_transcript`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobPutAuthorization {
    pub coordination_id: [u8; 32],
    pub capability_id: [u8; 32],
    pub signature: Signature,
}

/// `max(1, ceil(size / CHUNK_BYTES))`, or `None` above
/// [`MAX_ATTACHMENT_BYTES`].
fn chunk_count(size: u64) -> Option<usize> {
    if size > MAX_ATTACHMENT_BYTES {
        return None;
    }
    let size = usize::try_from(size).ok()?;
    Some(size.div_ceil(CHUNK_BYTES).max(1))
}

/// The plaintext bytes chunk `index` of `count` carries, before padding.
fn chunk_plaintext_len(size: u64, count: usize, index: usize) -> usize {
    if index + 1 < count {
        CHUNK_BYTES
    } else {
        usize::try_from(size).unwrap_or(usize::MAX) - (count - 1) * CHUNK_BYTES
    }
}

/// The sealed plaintext length of chunk `index`: full chunks stay full, and
/// the last is padded to `min(CHUNK_BYTES, max(1024, next_power_of_two(r)))`.
fn chunk_padded_len(size: u64, count: usize, index: usize) -> usize {
    let plaintext = chunk_plaintext_len(size, count, index);
    if index + 1 < count {
        plaintext
    } else {
        plaintext
            .next_power_of_two()
            .clamp(MIN_TAIL_BYTES, CHUNK_BYTES)
    }
}
