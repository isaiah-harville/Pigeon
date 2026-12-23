// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The sealed form of a fact, the same for every place history is kept.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::HistoryError;
use super::fact::FactId;
use super::key::{EntryKeys, HistoryKeyId, mac};

const ENTRY_DOMAIN: &[u8] = b"pigeon.history-entry.v1";
const LOCAL_DOMAIN: &[u8] = b"pigeon.history-local.v1";
const NAME_LABEL: &[u8] = b"name";
const FORMAT: u8 = 1;
const MIN_PADDED: usize = 256;
/// The largest padded fact: a full message with every thumbnail fits.
const MAX_PADDED: usize = 256 * 1024;
const LENGTH_BYTES: usize = 4;

/// What a store files an entry under. It is derived from the fact with a key,
/// so it shows no message id, and two devices that write the same fact under
/// the same key use the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntryName(pub [u8; 16]);

/// One sealed fact, and the only form of history that can be serialized. A
/// store sees its size to the next power of two, its name, and which key
/// opens it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedEntry {
    pub name: EntryName,
    pub key_id: HistoryKeyId,
    /// A format byte, a 24-byte nonce, and XChaCha20-Poly1305 output.
    pub bytes: Vec<u8>,
}

impl EntryKeys {
    pub(crate) fn name(&self, id: FactId) -> EntryName {
        EntryName(mac(&self.name, NAME_LABEL, &[&id.0]))
    }

    pub(crate) fn seal(&self, id: FactId, fact: &[u8]) -> Result<SealedEntry, HistoryError> {
        let name = self.name(id);
        let mut bytes = vec![FORMAT];
        bytes.extend(self.encrypt(&associated_data(self.id, name), &pad(fact)?)?);
        Ok(SealedEntry {
            name,
            key_id: self.id,
            bytes,
        })
    }

    /// Opens an entry sealed under this key and this name. An entry filed
    /// under another entry's name does not open.
    pub(crate) fn open(&self, name: EntryName, bytes: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let (format, sealed) = bytes.split_first()?;
        if *format != FORMAT || sealed.len() > MAX_PADDED + 64 {
            return None;
        }
        unpad(self.decrypt(&associated_data(self.id, name), sealed)?)
    }

    /// Seals this device's own bookkeeping, such as a send in progress.
    pub(crate) fn seal_local(&self, label: &str, bytes: &[u8]) -> Result<Vec<u8>, HistoryError> {
        self.encrypt(&[LOCAL_DOMAIN, label.as_bytes()].concat(), bytes)
    }

    pub(crate) fn open_local(&self, label: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        self.decrypt(&[LOCAL_DOMAIN, label.as_bytes()].concat(), sealed)
    }
}

/// `"pigeon.history-entry.v1" || key id || name`.
fn associated_data(key: HistoryKeyId, name: EntryName) -> Vec<u8> {
    [ENTRY_DOMAIN, &key.0, &name.0].concat()
}

/// The length as a big-endian `u32`, the fact, and zeros up to a power of two.
fn pad(fact: &[u8]) -> Result<Zeroizing<Vec<u8>>, HistoryError> {
    let padded = (LENGTH_BYTES + fact.len())
        .next_power_of_two()
        .max(MIN_PADDED);
    if padded > MAX_PADDED {
        return Err(HistoryError::TooLarge);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(padded));
    bytes.extend_from_slice(&(fact.len() as u32).to_be_bytes());
    bytes.extend_from_slice(fact);
    bytes.resize(padded, 0);
    Ok(bytes)
}

fn unpad(mut bytes: Zeroizing<Vec<u8>>) -> Option<Zeroizing<Vec<u8>>> {
    let (length, padded) = bytes.split_first_chunk::<LENGTH_BYTES>()?;
    let length = u32::from_be_bytes(*length) as usize;
    if length > padded.len() || padded[length..].iter().any(|byte| *byte != 0) {
        return None;
    }
    bytes.drain(..LENGTH_BYTES);
    bytes.truncate(length);
    Some(bytes)
}
