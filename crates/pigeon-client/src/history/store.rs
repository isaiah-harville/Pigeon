// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host supplies to keep history somewhere besides this device. Neither
//! trait ever sees plaintext, and a store is not trusted: what it changes or
//! moves does not open.

use std::sync::Arc;

use super::HistoryStoreError;
use super::key::{HistoryKey, HistoryKeyId};
use super::recovery::{RecoveryCopy, RecoverySetup};
use super::seal::{EntryName, SealedEntry};

/// Whether the client keeps message history, and where.
#[derive(Clone, Default)]
pub enum HistoryOption {
    /// The host keeps its own history (ADR 0006).
    #[default]
    None,
    /// In the vault's directory on this device, and nowhere else.
    Local,
    /// On this device, and sealed in `store` for the person's other devices.
    /// [`sync_history`](crate::client::sync_history) moves entries both ways.
    Store {
        keys: Arc<dyn HistoryKeys>,
        store: Arc<dyn HistoryStore>,
    },
    /// On this device, and sealed in `store` as a backup that only a recovery
    /// key opens, for an app whose devices share no keys. Nothing is sent
    /// before [`Client::confirm_recovery_key`](crate::client::Client::confirm_recovery_key).
    Backup { store: Arc<dyn HistoryStore> },
}

/// Where the person's devices keep their history keys. Keys are added and
/// removed, never changed, so two devices that each add one end up with both.
pub trait HistoryKeys: Send + Sync {
    fn all(&self) -> Result<Vec<HistoryKey>, HistoryStoreError>;
    /// Adding a key that is already there does nothing.
    fn add(&self, key: &HistoryKey) -> Result<(), HistoryStoreError>;
    /// Removing a key that is not there does nothing.
    fn remove(&self, id: HistoryKeyId) -> Result<(), HistoryStoreError>;
    /// The recovery keys that are in use. Like history keys, setups are added
    /// and removed, never changed.
    fn recovery(&self) -> Result<Vec<RecoverySetup>, HistoryStoreError>;
    fn add_recovery(&self, setup: &RecoverySetup) -> Result<(), HistoryStoreError>;
    fn remove_recovery(&self, id: [u8; 16]) -> Result<(), HistoryStoreError>;
}

/// Names one sealed attachment chunk, by [`pigeon_core::blob_locator`].
pub type MediaId = [u8; 32];

/// A place that keeps sealed entries for all of a person's devices.
pub trait HistoryStore: Send + Sync {
    /// Names whose store this is, such as an account, the same way each time.
    /// When it changes, the client stops until
    /// [`restart_history_store`](crate::client::restart_history_store), so one
    /// account's history never goes to another.
    fn owner(&self) -> Result<Vec<u8>, HistoryStoreError>;
    /// Makes a store that reports [`HistoryStoreError::Erased`] usable again,
    /// empty. Any other store stays as it is.
    fn restore(&self) -> Result<(), HistoryStoreError>;
    /// Files each entry under its name, replacing one already there. Returns
    /// once they are stored.
    fn put(&self, entries: &[SealedEntry]) -> Result<(), HistoryStoreError>;
    /// Deletes the named entries. A name that is not there is ignored.
    fn remove(&self, names: &[EntryName]) -> Result<(), HistoryStoreError>;
    /// What was put after `since`, or everything for `None`. An entry may be
    /// given again, in any order. It does not report removals: only a sealed
    /// marker deletes anything on a device. A store that no longer knows
    /// `since` starts over from the first entry.
    fn changes(&self, since: Option<&[u8]>) -> Result<Changes, HistoryStoreError>;
    fn put_media(&self, id: &MediaId, sealed: &[u8]) -> Result<(), HistoryStoreError>;
    fn media(&self, id: &MediaId) -> Result<Option<Vec<u8>>, HistoryStoreError>;
    fn remove_media(&self, ids: &[MediaId]) -> Result<(), HistoryStoreError>;
    /// Deletes every entry and all media, and leaves the recovery copies.
    fn clear(&self) -> Result<(), HistoryStoreError>;

    /// Every recovery copy, all of them each time. A store that a recovery key
    /// is used with has the three methods for them. A copy must last as long as
    /// the entries: without one, the recovery key opens nothing.
    fn recovery_copies(&self) -> Result<Vec<RecoveryCopy>, HistoryStoreError> {
        Err(no_recovery_copies())
    }
    /// Files a copy under its name, replacing one already there. Returns once
    /// it is stored.
    fn put_recovery_copy(&self, _copy: &RecoveryCopy) -> Result<(), HistoryStoreError> {
        Err(no_recovery_copies())
    }
    /// Deletes the named copies. A name that is not there is ignored.
    fn remove_recovery_copies(&self, _names: &[[u8; 16]]) -> Result<(), HistoryStoreError> {
        Err(no_recovery_copies())
    }
}

fn no_recovery_copies() -> HistoryStoreError {
    HistoryStoreError::Unavailable(
        "it keeps no recovery copies; implement the store's three methods for them".into(),
    )
}

#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub entries: Vec<SealedEntry>,
    /// Where the next call continues. Opaque to the client.
    pub cursor: Vec<u8>,
    /// Whether the next call has more to give now.
    pub more: bool,
}
