// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The core checkpoint in the vault, one sealed file for each chat, so a
//! message rewrites its own chat and not every other.
//!
//! `checkpoint.sealed` is the index. It holds what is not kept apart and names
//! the file of every part. A commit writes the changed parts to files with new
//! names, then replaces the index, then deletes the files the new index does
//! not name. Only the second step decides which generation there is: until the
//! rename lands, the old index and all its files are whole.
//!
//! A file's name is its vault label, which its seal authenticates, and no name
//! is used twice, so a file from another generation cannot stand in for one.
//! The names are random: a member id in one would tell whoever reads the
//! directory who this user talks to.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use pigeon_core::{
    NextCheckpoint, SealedCheckpoint, StateStore, StorageError, StoredCheckpoint, StoredPart,
};
use prost::Message;
use zeroize::Zeroizing;

use crate::vault::Vault;

const CHECKPOINT_LABEL: &str = "checkpoint";
const PART_LABEL: &str = "checkpoint-part.";
/// Starts an index. A checkpoint sealed as one object, by an older client or
/// an import, starts with its generation, which never gets here.
const INDEX_MAGIC: [u8; 8] = [0xff; 8];

pub struct SealedCheckpointStore {
    vault: Arc<Vault>,
    /// The generation this store last wrote. The vault's lock and the one
    /// `Client` that owns this store make it the checkpoint's only writer, so
    /// `replace` checks its expected generation against this instead of
    /// unsealing the index. Any failure clears it, and the next `replace`
    /// reads the vault again.
    written: Option<Written>,
}

#[derive(Default)]
struct Written {
    generation: u64,
    /// The label of each part's file, by part id.
    files: HashMap<Vec<u8>, String>,
}

#[derive(Clone, PartialEq, Message)]
struct Index {
    #[prost(uint64, tag = "1")]
    generation: u64,
    #[prost(bytes = "vec", tag = "2")]
    main: Vec<u8>,
    #[prost(message, repeated, tag = "3")]
    files: Vec<PartFile>,
}

#[derive(Clone, PartialEq, Message)]
struct PartFile {
    #[prost(bytes = "vec", tag = "1")]
    part_id: Vec<u8>,
    #[prost(string, tag = "2")]
    label: String,
}

enum Sealed {
    Whole(SealedCheckpoint),
    Index(Index),
}

impl SealedCheckpointStore {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self {
            vault,
            written: None,
        }
    }

    /// Seals a checkpoint another store made, whatever its generation, into
    /// a vault that has none. The next commit takes it apart.
    pub(crate) fn adopt(&mut self, checkpoint: SealedCheckpoint) -> Result<(), StorageError> {
        if self.read()?.is_some() {
            return Err(StorageError::Conflict);
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(40 + checkpoint.bytes.len()));
        plain.extend_from_slice(&checkpoint.generation.to_be_bytes());
        plain.extend_from_slice(&checkpoint.sha256);
        plain.extend_from_slice(&checkpoint.bytes);
        self.store(CHECKPOINT_LABEL, &plain)
    }

    fn read(&self) -> Result<Option<Sealed>, StorageError> {
        let Some(plain) = self.load_label(CHECKPOINT_LABEL)? else {
            return Ok(None);
        };
        if let Some(index) = plain.strip_prefix(&INDEX_MAGIC) {
            let index = Index::decode(index).map_err(|_| StorageError::Corrupt)?;
            return Ok(Some(Sealed::Index(index)));
        }
        let (generation, rest) = plain.split_first_chunk().ok_or(StorageError::Corrupt)?;
        let (sha256, bytes) = rest.split_first_chunk().ok_or(StorageError::Corrupt)?;
        Ok(Some(Sealed::Whole(SealedCheckpoint {
            generation: u64::from_be_bytes(*generation),
            sha256: *sha256,
            bytes: bytes.to_vec(),
        })))
    }

    fn read_written(&self) -> Result<Written, StorageError> {
        Ok(match self.read()? {
            None => Written::default(),
            Some(Sealed::Whole(checkpoint)) => Written {
                generation: checkpoint.generation,
                files: HashMap::new(),
            },
            Some(Sealed::Index(index)) => Written {
                generation: index.generation,
                files: index
                    .files
                    .into_iter()
                    .map(|file| (file.part_id, file.label))
                    .collect(),
            },
        })
    }

    /// Deletes what a crash left of a commit: files it wrote and never named,
    /// or files it replaced and did not get to delete. Those hold old message
    /// keys, so they do not wait for the next commit. A file that will not go
    /// must not keep the user out, and the next load tries again.
    fn sweep(&self, named: &[PartFile]) {
        let named: HashSet<_> = named.iter().map(|file| file.label.as_str()).collect();
        for label in self.vault.labels().unwrap_or_default() {
            if label.starts_with(PART_LABEL) && !named.contains(label.as_str()) {
                let _ = self.vault.remove(&label);
            }
        }
    }

    fn load_label(&self, label: &str) -> Result<Option<Zeroizing<Vec<u8>>>, StorageError> {
        self.vault.load(label).map_err(unavailable)
    }

    fn store(&self, label: &str, plaintext: &[u8]) -> Result<(), StorageError> {
        self.vault.store(label, plaintext).map_err(unavailable)
    }
}

impl StateStore for SealedCheckpointStore {
    fn load(&self) -> Result<Option<StoredCheckpoint>, StorageError> {
        let index = match self.read()? {
            Some(Sealed::Index(index)) => index,
            Some(Sealed::Whole(checkpoint)) => {
                self.sweep(&[]);
                return Ok(Some(StoredCheckpoint::Whole(checkpoint)));
            }
            None => return Ok(None),
        };
        self.sweep(&index.files);
        let labels: Vec<_> = index.files.iter().map(|file| file.label.as_str()).collect();
        let loaded = self.vault.load_all(&labels).map_err(unavailable)?;
        let parts = index
            .files
            .iter()
            .zip(loaded)
            .map(|(file, bytes)| {
                Ok(StoredPart {
                    id: file.part_id.clone(),
                    bytes: bytes.ok_or(StorageError::Corrupt)?.to_vec(),
                })
            })
            .collect::<Result<_, StorageError>>()?;
        Ok(Some(StoredCheckpoint::Parts {
            generation: index.generation,
            main: index.main,
            parts,
        }))
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: &NextCheckpoint,
    ) -> Result<(), StorageError> {
        let mut before = match self.written.take() {
            Some(written) => written,
            None => self.read_written()?,
        };
        if before.generation != expected_generation {
            return Err(StorageError::Conflict);
        }
        let mut files = HashMap::new();
        let mut new_files = Vec::new();
        for part in next.parts() {
            let kept = (!part.is_changed())
                .then(|| before.files.remove(&part.id()))
                .flatten();
            let label = match kept {
                Some(label) => label,
                None => {
                    let label = new_label()?;
                    new_files.push((label.clone(), Zeroizing::new(part.encode())));
                    label
                }
            };
            files.insert(part.id(), label);
        }
        self.vault.store_new(&new_files).map_err(unavailable)?;

        let index = Index {
            generation: next.generation(),
            main: next.main(),
            files: files
                .iter()
                .map(|(part_id, label)| PartFile {
                    part_id: part_id.clone(),
                    label: label.clone(),
                })
                .collect(),
        };
        let mut plain = Zeroizing::new(INDEX_MAGIC.to_vec());
        index
            .encode(&mut *plain)
            .map_err(|_| StorageError::Corrupt)?;
        self.store(CHECKPOINT_LABEL, &plain)?;

        // The commit is durable, so a file that will not go is not a failure.
        // The next load tries again.
        for replaced in before.files.values() {
            let _ = self.vault.remove(replaced);
        }
        self.written = Some(Written {
            generation: next.generation(),
            files,
        });
        Ok(())
    }
}

fn new_label() -> Result<String, StorageError> {
    let mut name = [0u8; 16];
    getrandom::getrandom(&mut name).map_err(|_| StorageError::Unavailable)?;
    Ok(format!("{PART_LABEL}{}", hex::encode(name)))
}

fn unavailable(_: crate::vault::VaultError) -> StorageError {
    StorageError::Unavailable
}

#[cfg(test)]
#[path = "checkpoint_tests.rs"]
mod tests;
