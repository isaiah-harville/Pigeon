// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Attachment blobs (blob protocol 1 on `/blob/ws`, docs/design/attachments.md).
//! A blob is one sealed chunk of an encrypted attachment, stored under its
//! content-addressed locator and charged to a scope: the recipient's mailbox
//! for a 1:1 attachment, the group for a group one. Blobs live only on disk,
//! in their own database, so the post-quantum cutover never sees them.

use sha2::{Digest, Sha256};

use crate::limits::MAX_BLOB_BYTES;

pub(crate) mod connection;
mod protocol;
mod store;

#[cfg(test)]
mod corpus_tests;

#[cfg(test)]
mod tests;

pub use store::Service;
#[cfg(test)]
pub use store::Store;

pub const LOCATOR_DOMAIN: &[u8] = b"pigeon/attachment-blob/v1";

/// Fixed by the protocol, not the operator: 4,096 full chunks are 4 GiB, past
/// any byte quota a scope gets by default.
pub const MAX_BLOBS_PER_SCOPE: usize = 4096;

/// Who pays for a blob. A mailbox and a group with the same 32 bytes are
/// different scopes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Scope {
    Mailbox([u8; 32]),
    Group([u8; 32]),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub max_scope_bytes: u64,
    pub max_blobs_per_scope: usize,
    pub max_total_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PutError {
    Rejected,
    AtCapacity,
}

/// `SHA-256("pigeon/attachment-blob/v1" || blob)`, as `pigeon-core`'s
/// `blob_locator` computes it.
pub fn blob_locator(blob: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(LOCATOR_DOMAIN);
    hash.update(blob);
    hash.finalize().into()
}

/// Blob bytes that hash to their locator and have the length the put declared.
#[derive(Debug)]
pub struct Blob {
    locator: [u8; 32],
    bytes: Vec<u8>,
}

impl Blob {
    pub fn verify(locator: [u8; 32], size: u64, bytes: Vec<u8>) -> Result<Self, PutError> {
        if bytes.is_empty()
            || bytes.len() > MAX_BLOB_BYTES
            || bytes.len() as u64 != size
            || blob_locator(&bytes) != locator
        {
            return Err(PutError::Rejected);
        }
        Ok(Self { locator, bytes })
    }

    pub fn locator(&self) -> &[u8; 32] {
        &self.locator
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
