// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;

use pigeon_core::{SealedCheckpoint, StateStore, StorageError};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::vault::Vault;

const CHECKPOINT_LABEL: &str = "checkpoint";

/// Seals the core checkpoint (MLS chats, pending effects) in the
/// vault. `replace` returns only after the new generation is durable.
pub struct SealedCheckpointStore {
    vault: Arc<Vault>,
    /// The generation this store last wrote. The vault's lock and the one
    /// `Client` that owns this store make it the checkpoint's only writer, so
    /// `replace` checks its expected generation against this instead of
    /// unsealing the whole previous checkpoint. Any failure clears it, and
    /// the next `replace` reads the vault again.
    written: Option<u64>,
}

impl SealedCheckpointStore {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self {
            vault,
            written: None,
        }
    }

    /// Seals a checkpoint another store made, whatever its generation, into
    /// a vault that has none.
    pub(crate) fn adopt(&mut self, checkpoint: SealedCheckpoint) -> Result<(), StorageError> {
        if self.read()?.is_some() {
            return Err(StorageError::Conflict);
        }
        self.write(checkpoint)
    }

    fn write(&mut self, next: SealedCheckpoint) -> Result<(), StorageError> {
        let mut plain = Zeroizing::new(Vec::with_capacity(40 + next.bytes.len()));
        plain.extend_from_slice(&next.generation.to_be_bytes());
        plain.extend_from_slice(&next.sha256);
        plain.extend_from_slice(&next.bytes);
        self.vault
            .store(CHECKPOINT_LABEL, &plain)
            .map_err(|_| StorageError::Unavailable)?;
        self.written = Some(next.generation);
        Ok(())
    }

    fn read(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        let Some(plain) = self
            .vault
            .load(CHECKPOINT_LABEL)
            .map_err(|_| StorageError::Unavailable)?
        else {
            return Ok(None);
        };
        if plain.len() < 8 + 32 {
            return Err(StorageError::Corrupt);
        }
        let generation = u64::from_be_bytes(plain[..8].try_into().unwrap());
        let sha256: [u8; 32] = plain[8..40].try_into().unwrap();
        let bytes = plain[40..].to_vec();
        if Sha256::digest(&bytes).as_slice() != sha256 {
            return Err(StorageError::Corrupt);
        }
        Ok(Some(SealedCheckpoint {
            generation,
            bytes,
            sha256,
        }))
    }
}

impl StateStore for SealedCheckpointStore {
    fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        self.read()
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: SealedCheckpoint,
    ) -> Result<(), StorageError> {
        let current = match self.written.take() {
            Some(generation) => generation,
            None => self.read()?.map_or(0, |checkpoint| checkpoint.generation),
        };
        if current != expected_generation {
            return Err(StorageError::Conflict);
        }
        self.write(next)
    }
}
