// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host supplies to keep history somewhere besides this device. Neither
//! trait ever sees plaintext, and a store is not trusted: what it changes or
//! moves does not open.

use std::sync::Arc;

use super::key::{HistoryKey, HistoryKeyId};
use super::seal::{EntryName, SealedEntry};
use super::HistoryStoreError;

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
}

/// Where the person's devices keep their history keys. Keys are added and
/// removed, never changed, so two devices that each add one end up with both.
pub trait HistoryKeys: Send + Sync {
    fn all(&self) -> Result<Vec<HistoryKey>, HistoryStoreError>;
    /// Adding a key that is already there does nothing.
    fn add(&self, key: &HistoryKey) -> Result<(), HistoryStoreError>;
    /// Removing a key that is not there does nothing.
    fn remove(&self, id: HistoryKeyId) -> Result<(), HistoryStoreError>;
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
    /// Deletes every entry and all media.
    fn clear(&self) -> Result<(), HistoryStoreError>;
}

#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub entries: Vec<SealedEntry>,
    /// Where the next call continues. Opaque to the client.
    pub cursor: Vec<u8>,
    /// Whether the next call has more to give now.
    pub more: bool,
}
