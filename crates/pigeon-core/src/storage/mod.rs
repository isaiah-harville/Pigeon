mod checkpoint;
mod memory;
mod mls_state;
mod openmls;
mod openmls_codec;

use core::fmt;

pub use checkpoint::{NextCheckpoint, NextPart, StoredCheckpoint, StoredPart};
pub use memory::MemoryStateStore;
pub(crate) use mls_state::{MlsScope, holds_group};
pub use openmls::TransactionalOpenMlsStorage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedCheckpoint {
    pub generation: u64,
    pub bytes: Vec<u8>,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    Conflict,
    Unavailable,
    Corrupt,
}

impl fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict => formatter.write_str("checkpoint generation conflict"),
            Self::Unavailable => formatter.write_str("checkpoint storage unavailable"),
            Self::Corrupt => formatter.write_str("checkpoint is corrupt"),
        }
    }
}

impl std::error::Error for StorageError {}

/// Where the client keeps its state. A store that writes one object implements
/// [`WholeStateStore`] instead and gets this one with it.
pub trait StateStore: Send {
    /// Loads and authenticates the latest checkpoint. Production stores must
    /// unseal bytes inside this boundary; callers never receive storage keys.
    fn load(&self) -> Result<Option<StoredCheckpoint>, StorageError>;
    /// Atomically seals and replaces the checkpoint, returning only after the
    /// new generation is durable. Failure must leave the prior generation
    /// readable and unchanged: whatever a crash interrupts, a later load
    /// returns every part of one generation.
    fn replace(
        &mut self,
        expected_generation: u64,
        next: &NextCheckpoint,
    ) -> Result<(), StorageError>;
}

/// A store that writes a checkpoint as one object. Every commit then costs
/// what the whole client holds.
pub trait WholeStateStore: Send {
    /// As [`StateStore::load`].
    fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError>;
    /// As [`StateStore::replace`].
    fn replace(
        &mut self,
        expected_generation: u64,
        next: SealedCheckpoint,
    ) -> Result<(), StorageError>;
}

impl<S: WholeStateStore> StateStore for S {
    fn load(&self) -> Result<Option<StoredCheckpoint>, StorageError> {
        Ok(WholeStateStore::load(self)?.map(StoredCheckpoint::Whole))
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: &NextCheckpoint,
    ) -> Result<(), StorageError> {
        WholeStateStore::replace(self, expected_generation, next.whole()?)
    }
}
