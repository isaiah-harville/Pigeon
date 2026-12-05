// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Mutex;

use pigeon_core::wire_proto as proto;
use pigeon_core::{
    AttachmentOpener, AttachmentPointer, AttachmentSealer, BLOB_LOCATOR_BYTES, CHUNK_BYTES,
    MAX_ATTACHMENTS_PER_MESSAGE, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_POINTERS_BYTES,
    MAX_BLOB_BYTES, MAX_THUMBNAIL_BYTES,
};
use prost::Message;

use crate::PigeonError;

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

/// One sealed chunk: the blob a relay stores and the locator it is stored
/// under.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct SealedAttachmentChunk {
    pub locator: Vec<u8>,
    pub blob: Vec<u8>,
}

/// What the pointer says about an attachment besides where it is and its
/// key. Every field is the sender's claim.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AttachmentDescription {
    pub media_type: String,
    pub file_name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u32,
    pub thumbnail: Vec<u8>,
}

/// Seals one attachment a chunk at a time under a fresh key, remembering
/// each chunk's locator so [`FfiAttachmentSealer::pointer`] can name them.
/// The key leaves only inside the encoded pointer.
#[derive(uniffi::Object)]
pub struct FfiAttachmentSealer {
    sealer: AttachmentSealer,
    locators: Mutex<Vec<Option<[u8; BLOB_LOCATOR_BYTES]>>>,
}

#[uniffi::export]
impl FfiAttachmentSealer {
    /// A sealer for `size` plaintext bytes; over 100 MiB is
    /// [`PigeonError::ResourceLimit`].
    #[uniffi::constructor]
    pub fn new(size: u64) -> Result<std::sync::Arc<Self>, PigeonError> {
        let sealer = AttachmentSealer::new(size)?;
        let count = sealer.chunk_count();
        Ok(std::sync::Arc::new(Self {
            sealer,
            locators: Mutex::new(vec![None; count]),
        }))
    }

    pub fn chunk_count(&self) -> u32 {
        self.sealer.chunk_count() as u32
    }

    /// The plaintext length chunk `index` must have: `CHUNK_BYTES`, or the
    /// remainder for the last chunk.
    pub fn chunk_plaintext_len(&self, index: u32) -> Result<u64, PigeonError> {
        let count = self.sealer.chunk_count() as u64;
        let index = u64::from(index);
        if index >= count {
            return Err(PigeonError::MalformedBundle);
        }
        let chunk = CHUNK_BYTES as u64;
        Ok(if index + 1 < count {
            chunk
        } else {
            self.sealer.size() - (count - 1) * chunk
        })
    }

    pub fn seal(
        &self,
        index: u32,
        plaintext: Vec<u8>,
    ) -> Result<SealedAttachmentChunk, PigeonError> {
        let (locator, blob) = self.sealer.seal(index as usize, &plaintext)?;
        let mut locators = self.locators.lock().map_err(|_| PigeonError::Persistence)?;
        locators[index as usize] = Some(locator);
        Ok(SealedAttachmentChunk {
            locator: locator.to_vec(),
            blob,
        })
    }

    /// The validated, encoded `AttachmentPointer` for blobs stored on
    /// `relay_url`. Fails until every chunk is sealed, or when a field breaks
    /// a pointer rule.
    pub fn pointer(
        &self,
        relay_url: String,
        description: AttachmentDescription,
    ) -> Result<Vec<u8>, PigeonError> {
        let locators = self.locators.lock().map_err(|_| PigeonError::Persistence)?;
        let chunk_locators = locators
            .iter()
            .map(|locator| locator.map(|bytes| bytes.to_vec()))
            .collect::<Option<Vec<_>>>()
            .ok_or(PigeonError::MalformedBundle)?;
        let pointer = proto::AttachmentPointer {
            relay_url,
            chunk_locators,
            key: self.sealer.key().to_vec(),
            size: self.sealer.size(),
            media_type: description.media_type,
            file_name: description.file_name.unwrap_or_default(),
            width: description.width,
            height: description.height,
            duration_ms: description.duration_ms,
            thumbnail: description.thumbnail,
        };
        AttachmentPointer::from_proto(&pointer)?;
        Ok(pointer.encode_to_vec())
    }
}

/// Opens the blobs an encoded pointer names, one chunk at a time.
#[derive(uniffi::Object)]
pub struct FfiAttachmentOpener {
    opener: AttachmentOpener,
    locators: Vec<Vec<u8>>,
}

#[uniffi::export]
impl FfiAttachmentOpener {
    /// Parses and validates an encoded pointer.
    #[uniffi::constructor]
    pub fn new(pointer: Vec<u8>) -> Result<std::sync::Arc<Self>, PigeonError> {
        let pointer = decode_pointer(&pointer)?;
        Ok(std::sync::Arc::new(Self {
            opener: AttachmentOpener::new(&pointer),
            locators: pointer
                .chunk_locators()
                .iter()
                .map(|locator| locator.to_vec())
                .collect(),
        }))
    }

    /// The locators to fetch, in chunk order.
    pub fn locators(&self) -> Vec<Vec<u8>> {
        self.locators.clone()
    }

    /// Chunk `index`'s plaintext without padding. A blob that does not hash
    /// to its locator or does not authenticate is
    /// [`PigeonError::Decryption`].
    pub fn open(&self, index: u32, blob: Vec<u8>) -> Result<Vec<u8>, PigeonError> {
        Ok(self.opener.open(index as usize, &blob)?)
    }
}

fn decode_pointer(bytes: &[u8]) -> Result<AttachmentPointer, PigeonError> {
    let pointer =
        proto::AttachmentPointer::decode(bytes).map_err(|_| PigeonError::MalformedBundle)?;
    Ok(AttachmentPointer::from_proto(&pointer)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description() -> AttachmentDescription {
        AttachmentDescription {
            media_type: "image/jpeg".into(),
            file_name: Some("photo.jpg".into()),
            width: 4,
            height: 3,
            duration_ms: 0,
            thumbnail: vec![0xFF, 0xD8],
        }
    }

    fn seal_all(sealer: &FfiAttachmentSealer, plaintext: &[u8]) -> Vec<Vec<u8>> {
        let mut offset = 0usize;
        (0..sealer.chunk_count())
            .map(|index| {
                let len = sealer.chunk_plaintext_len(index).unwrap() as usize;
                let chunk = plaintext[offset..offset + len].to_vec();
                offset += len;
                sealer.seal(index, chunk).unwrap().blob
            })
            .collect()
    }

    #[test]
    fn a_sealed_attachment_opens_chunk_by_chunk_from_its_pointer() {
        let plaintext: Vec<u8> = (0..CHUNK_BYTES + 5000).map(|i| i as u8).collect();
        let sealer = FfiAttachmentSealer::new(plaintext.len() as u64).unwrap();
        assert_eq!(sealer.chunk_count(), 2);
        let blobs = seal_all(&sealer, &plaintext);
        let pointer = sealer
            .pointer("wss://relay.example".into(), description())
            .unwrap();
        let opener = FfiAttachmentOpener::new(pointer).unwrap();
        assert_eq!(opener.locators().len(), 2);
        let mut opened = Vec::new();
        for (index, blob) in blobs.into_iter().enumerate() {
            opened.extend(opener.open(index as u32, blob).unwrap());
        }
        assert_eq!(opened, plaintext);
    }

    #[test]
    fn a_pointer_needs_every_chunk_sealed() {
        let sealer = FfiAttachmentSealer::new((CHUNK_BYTES + 1) as u64).unwrap();
        sealer.seal(0, vec![0; CHUNK_BYTES]).unwrap();
        assert!(matches!(
            sealer.pointer("wss://relay.example".into(), description()),
            Err(PigeonError::MalformedBundle)
        ));
    }

    #[test]
    fn a_pointer_that_breaks_a_rule_is_refused() {
        let sealer = FfiAttachmentSealer::new(3).unwrap();
        seal_all(&sealer, b"abc");
        let mut bad = description();
        bad.file_name = Some("../etc".into());
        assert!(sealer.pointer("wss://relay.example".into(), bad).is_err());
        assert!(sealer
            .pointer("https://relay.example".into(), description())
            .is_err());
    }

    #[test]
    fn a_tampered_blob_does_not_open() {
        let sealer = FfiAttachmentSealer::new(3).unwrap();
        let mut blobs = seal_all(&sealer, b"abc");
        let pointer = sealer
            .pointer("wss://relay.example".into(), description())
            .unwrap();
        blobs[0][0] ^= 1;
        let opener = FfiAttachmentOpener::new(pointer).unwrap();
        assert!(matches!(
            opener.open(0, blobs.remove(0)),
            Err(PigeonError::Decryption)
        ));
    }

    #[test]
    fn an_oversized_attachment_is_refused() {
        assert!(matches!(
            FfiAttachmentSealer::new(MAX_ATTACHMENT_BYTES + 1),
            Err(PigeonError::ResourceLimit)
        ));
    }
}
