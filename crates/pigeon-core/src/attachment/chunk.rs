use core::fmt;

use aes_gcm::aead::AeadInPlace;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use zeroize::{Zeroize, ZeroizeOnDrop};

use super::{
    ATTACHMENT_KEY_BYTES, AttachmentPointer, BLOB_LOCATOR_BYTES, blob_locator, chunk_count,
    chunk_padded_len, chunk_plaintext_len,
};
use crate::Error;

const CHUNK_AAD_DOMAIN: &[u8] = b"pigeon/attachment-chunk/v1";

/// One attachment's AES-256-GCM key. Wiped on drop and never printed.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub(super) struct AttachmentKey([u8; ATTACHMENT_KEY_BYTES]);

impl AttachmentKey {
    pub(super) fn from_bytes(bytes: [u8; ATTACHMENT_KEY_BYTES]) -> Self {
        Self(bytes)
    }

    pub(super) fn as_bytes(&self) -> &[u8; ATTACHMENT_KEY_BYTES] {
        &self.0
    }

    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&self.0.into())
    }
}

impl fmt::Debug for AttachmentKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AttachmentKey(..)")
    }
}

/// Seals one attachment a chunk at a time under a fresh random key, so a
/// host never holds a whole video.
#[derive(Debug)]
pub struct AttachmentSealer {
    key: AttachmentKey,
    size: u64,
    chunk_count: usize,
}

impl AttachmentSealer {
    /// A sealer for `size` plaintext bytes. Over
    /// [`super::MAX_ATTACHMENT_BYTES`] is a [`Error::ResourceLimit`].
    pub fn new(size: u64) -> Result<Self, Error> {
        let chunk_count = chunk_count(size).ok_or(Error::ResourceLimit("attachment bytes"))?;
        let mut key = AttachmentKey::from_bytes([0; ATTACHMENT_KEY_BYTES]);
        getrandom::getrandom(&mut key.0).map_err(|_| Error::Entropy)?;
        Ok(Self {
            key,
            size,
            chunk_count,
        })
    }

    /// The key the pointer carries.
    pub fn key(&self) -> &[u8; ATTACHMENT_KEY_BYTES] {
        self.key.as_bytes()
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn chunk_count(&self) -> usize {
        self.chunk_count
    }

    /// Seals chunk `index` and returns its locator and blob. Every chunk but
    /// the last is exactly [`super::CHUNK_BYTES`] of plaintext; the last is
    /// the remainder of `size`.
    pub fn seal(
        &self,
        index: usize,
        plaintext: &[u8],
    ) -> Result<([u8; BLOB_LOCATOR_BYTES], Vec<u8>), Error> {
        if index >= self.chunk_count
            || plaintext.len() != chunk_plaintext_len(self.size, self.chunk_count, index)
        {
            return Err(Error::MalformedBundle);
        }
        let mut blob = vec![0; chunk_padded_len(self.size, self.chunk_count, index)];
        blob[..plaintext.len()].copy_from_slice(plaintext);
        self.key
            .cipher()
            .encrypt_in_place(
                &nonce(index),
                &associated_data(index, self.chunk_count)?,
                &mut blob,
            )
            .map_err(|_| Error::ResourceLimit("attachment chunk bytes"))?;
        Ok((blob_locator(&blob), blob))
    }
}

/// Opens the blobs a validated [`AttachmentPointer`] names.
#[derive(Debug)]
pub struct AttachmentOpener {
    key: AttachmentKey,
    size: u64,
    locators: Vec<[u8; BLOB_LOCATOR_BYTES]>,
}

impl AttachmentOpener {
    pub fn new(pointer: &AttachmentPointer) -> Self {
        Self {
            key: pointer.key().clone(),
            size: pointer.size(),
            locators: pointer.chunk_locators().to_vec(),
        }
    }

    pub fn chunk_count(&self) -> usize {
        self.locators.len()
    }

    /// Opens chunk `index` and returns its plaintext without padding. A blob
    /// that does not hash to its locator or does not authenticate is
    /// [`Error::Decryption`]; a wrong length or nonzero padding is
    /// [`Error::MalformedBundle`].
    pub fn open(&self, index: usize, blob: &[u8]) -> Result<Vec<u8>, Error> {
        let count = self.chunk_count();
        let expected = self.locators.get(index).ok_or(Error::MalformedBundle)?;
        if blob_locator(blob) != *expected {
            return Err(Error::Decryption);
        }
        let mut plaintext = blob.to_vec();
        self.key
            .cipher()
            .decrypt_in_place(
                &nonce(index),
                &associated_data(index, count)?,
                &mut plaintext,
            )
            .map_err(|_| Error::Decryption)?;
        if plaintext.len() != chunk_padded_len(self.size, count, index) {
            return Err(Error::MalformedBundle);
        }
        let content = chunk_plaintext_len(self.size, count, index);
        if plaintext[content..].iter().any(|byte| *byte != 0) {
            return Err(Error::MalformedBundle);
        }
        plaintext.truncate(content);
        Ok(plaintext)
    }

    /// Opens every chunk in order and returns the first `size` bytes. Any
    /// failure is an error for the whole attachment, never partial output.
    pub fn open_all<B: AsRef<[u8]>>(&self, blobs: &[B]) -> Result<Vec<u8>, Error> {
        if blobs.len() != self.chunk_count() {
            return Err(Error::MalformedBundle);
        }
        let mut plaintext = Vec::with_capacity(usize::try_from(self.size).unwrap_or_default());
        for (index, blob) in blobs.iter().enumerate() {
            plaintext.extend_from_slice(&self.open(index, blob.as_ref())?);
        }
        Ok(plaintext)
    }
}

/// Four zero bytes, then `index` as a big-endian `u64`.
fn nonce(index: usize) -> Nonce<aes_gcm::aead::consts::U12> {
    let mut nonce = [0; 12];
    nonce[4..].copy_from_slice(&(index as u64).to_be_bytes());
    nonce.into()
}

/// `"pigeon/attachment-chunk/v1" || u32be(index) || u32be(count)`.
fn associated_data(index: usize, count: usize) -> Result<Vec<u8>, Error> {
    let index = u32::try_from(index).map_err(|_| Error::MalformedBundle)?;
    let count = u32::try_from(count).map_err(|_| Error::MalformedBundle)?;
    let mut data = Vec::with_capacity(CHUNK_AAD_DOMAIN.len() + 8);
    data.extend_from_slice(CHUNK_AAD_DOMAIN);
    data.extend_from_slice(&index.to_be_bytes());
    data.extend_from_slice(&count.to_be_bytes());
    Ok(data)
}
