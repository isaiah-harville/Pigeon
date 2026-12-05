use prost::Message;

use super::chunk::AttachmentKey;
use super::{
    BLOB_LOCATOR_BYTES, MAX_ATTACHMENT_POINTERS_BYTES, MAX_ATTACHMENTS_PER_MESSAGE,
    MAX_FILE_NAME_BYTES, MAX_MEDIA_TYPE_BYTES, MAX_THUMBNAIL_BYTES, chunk_count,
};
use crate::Error;
use crate::wire::proto;

/// A validated attachment pointer: where an attachment's blobs are and how to
/// open them. Parsing checks every rule in `docs/design/attachments.md`, so a
/// value of this type is always well formed. The name, type, dimensions, and
/// thumbnail are still the sender's claims.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentPointer {
    relay_url: String,
    chunk_locators: Vec<[u8; BLOB_LOCATOR_BYTES]>,
    key: AttachmentKey,
    size: u64,
    media_type: String,
    file_name: Option<String>,
    width: u32,
    height: u32,
    duration_ms: u32,
    thumbnail: Vec<u8>,
}

impl AttachmentPointer {
    pub fn from_proto(pointer: &proto::AttachmentPointer) -> Result<Self, Error> {
        if !is_blob_relay_url(&pointer.relay_url) {
            return Err(Error::MalformedBundle);
        }
        let count = chunk_count(pointer.size).ok_or(Error::ResourceLimit("attachment bytes"))?;
        if pointer.chunk_locators.len() != count {
            return Err(Error::MalformedBundle);
        }
        let chunk_locators = pointer
            .chunk_locators
            .iter()
            .map(|locator| locator.as_slice().try_into())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::MalformedBundle)?;
        let key = AttachmentKey::from_bytes(
            pointer
                .key
                .as_slice()
                .try_into()
                .map_err(|_| Error::InvalidKey)?,
        );
        if !is_media_type(&pointer.media_type) || !is_file_name(&pointer.file_name) {
            return Err(Error::MalformedBundle);
        }
        if pointer.thumbnail.len() > MAX_THUMBNAIL_BYTES {
            return Err(Error::ResourceLimit("attachment thumbnail bytes"));
        }
        Ok(Self {
            relay_url: pointer.relay_url.clone(),
            chunk_locators,
            key,
            size: pointer.size,
            media_type: pointer.media_type.clone(),
            file_name: (!pointer.file_name.is_empty()).then(|| pointer.file_name.clone()),
            width: pointer.width,
            height: pointer.height,
            duration_ms: pointer.duration_ms,
            thumbnail: pointer.thumbnail.clone(),
        })
    }

    pub fn to_proto(&self) -> proto::AttachmentPointer {
        proto::AttachmentPointer {
            relay_url: self.relay_url.clone(),
            chunk_locators: self
                .chunk_locators
                .iter()
                .map(|locator| locator.to_vec())
                .collect(),
            key: self.key.as_bytes().to_vec(),
            size: self.size,
            media_type: self.media_type.clone(),
            file_name: self.file_name.clone().unwrap_or_default(),
            width: self.width,
            height: self.height,
            duration_ms: self.duration_ms,
            thumbnail: self.thumbnail.clone(),
        }
    }

    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    pub fn chunk_locators(&self) -> &[[u8; BLOB_LOCATOR_BYTES]] {
        &self.chunk_locators
    }

    pub(super) fn key(&self) -> &AttachmentKey {
        &self.key
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    pub fn file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    pub fn thumbnail(&self) -> &[u8] {
        &self.thumbnail
    }
}

/// Parses one message's pointers: at most [`MAX_ATTACHMENTS_PER_MESSAGE`],
/// at most [`MAX_ATTACHMENT_POINTERS_BYTES`] encoded, and each valid.
pub(crate) fn parse_attachments(
    pointers: &[proto::AttachmentPointer],
) -> Result<Vec<AttachmentPointer>, Error> {
    check_message_attachments(pointers)?;
    pointers.iter().map(AttachmentPointer::from_proto).collect()
}

/// The per-message limits, for pointers that are already valid one by one.
pub(crate) fn check_message_attachments(
    pointers: &[proto::AttachmentPointer],
) -> Result<(), Error> {
    if pointers.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return Err(Error::ResourceLimit("attachments per message"));
    }
    let encoded: usize = pointers.iter().map(Message::encoded_len).sum();
    if encoded > MAX_ATTACHMENT_POINTERS_BYTES {
        return Err(Error::ResourceLimit("attachment pointer bytes"));
    }
    Ok(())
}

/// A relay URL the blob socket can reach: `wss://`, or `ws://` for local
/// relays, as contact cards allow.
fn is_blob_relay_url(url: &str) -> bool {
    (url.starts_with("wss://") || url.starts_with("ws://")) && crate::identity::is_relay_url(url)
}

/// 1..=127 bytes of printable ASCII with exactly one `/`.
fn is_media_type(media_type: &str) -> bool {
    (1..=MAX_MEDIA_TYPE_BYTES).contains(&media_type.len())
        && media_type.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        && media_type.bytes().filter(|byte| *byte == b'/').count() == 1
}

/// Empty, or at most 255 bytes with no path separator, NUL, or control
/// character.
fn is_file_name(file_name: &str) -> bool {
    file_name.len() <= MAX_FILE_NAME_BYTES
        && !file_name
            .chars()
            .any(|character| matches!(character, '/' | '\\') || character.is_control())
}
