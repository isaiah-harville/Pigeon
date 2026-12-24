// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A store and a key store in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::history::*;

#[derive(Default)]
struct Shelf {
    /// Newest put last. An entry keeps the place of its last put.
    entries: BTreeMap<u64, SealedEntry>,
    media: BTreeMap<MediaId, Vec<u8>>,
    copies: BTreeMap<[u8; 16], Vec<u8>>,
    next: u64,
}

/// A store like CloudKit's: the last put under a name wins, and a reader gets
/// what changed since its cursor.
#[derive(Clone, Default)]
pub(crate) struct MemoryStore {
    shelf: Arc<Mutex<Shelf>>,
    /// Calls left before one fails, for tests that stop a sync part way.
    pub(crate) fail_after: Arc<Mutex<Option<usize>>>,
    /// Whose store it is now.
    pub(crate) owner: Arc<Mutex<u8>>,
    pub(crate) erased: Arc<Mutex<bool>>,
    /// The latest time at which a device wrote here.
    pub(crate) latest: Arc<Mutex<i64>>,
    /// Every recovery copy it was ever given.
    pub(crate) ever: Arc<Mutex<Vec<RecoveryCopy>>>,
    /// Runs once, in the middle of the next `put`.
    pub(crate) during_put: Arc<Mutex<Option<Meanwhile>>>,
    /// Runs once, before the next `remove`.
    pub(crate) before_remove: Arc<Mutex<Option<Meanwhile>>>,
}

pub(crate) type Meanwhile = Box<dyn FnOnce() + Send>;

impl MemoryStore {
    pub(crate) fn entries(&self) -> Vec<SealedEntry> {
        let shelf = self.shelf.lock().unwrap();
        shelf.entries.values().cloned().collect()
    }

    pub(crate) fn copies(&self) -> Vec<RecoveryCopy> {
        let shelf = self.shelf.lock().unwrap();
        let copy = |(name, bytes): (&[u8; 16], &Vec<u8>)| RecoveryCopy {
            name: *name,
            bytes: bytes.clone(),
        };
        shelf.copies.iter().map(copy).collect()
    }

    pub(crate) fn replace_copies(&self, copies: Vec<RecoveryCopy>) {
        self.shelf.lock().unwrap().copies = copies
            .into_iter()
            .map(|copy| (copy.name, copy.bytes))
            .collect();
    }

    /// What someone who took the store away has.
    pub(in crate::history) fn copy_of(&self) -> Self {
        let taken = Self::default();
        taken.replace(self.entries());
        taken.replace_copies(self.copies());
        *taken.latest.lock().unwrap() = *self.latest.lock().unwrap();
        taken
    }

    /// How many entries were ever written.
    pub(in crate::history) fn writes(&self) -> u64 {
        self.shelf.lock().unwrap().next
    }

    pub(in crate::history) fn media_ids(&self) -> Vec<MediaId> {
        self.shelf.lock().unwrap().media.keys().copied().collect()
    }

    pub(in crate::history) fn replace(&self, entries: Vec<SealedEntry>) {
        let mut shelf = self.shelf.lock().unwrap();
        shelf.entries.clear();
        for entry in entries {
            let at = shelf.next;
            shelf.next += 1;
            shelf.entries.insert(at, entry);
        }
    }

    fn call(&self) -> Result<(), HistoryStoreError> {
        if *self.erased.lock().unwrap() {
            return Err(HistoryStoreError::Erased);
        }
        let mut left = self.fail_after.lock().unwrap();
        match left.as_mut() {
            Some(0) => {
                *left = None;
                Err(HistoryStoreError::Unavailable("injected".into()))
            }
            Some(calls) => {
                *calls -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl HistoryStore for MemoryStore {
    fn owner(&self) -> Result<Vec<u8>, HistoryStoreError> {
        Ok(vec![*self.owner.lock().unwrap()])
    }

    fn restore(&self) -> Result<(), HistoryStoreError> {
        *self.erased.lock().unwrap() = false;
        Ok(())
    }

    /// A failure stores the first half, as an interrupted upload would.
    fn put(&self, entries: &[SealedEntry]) -> Result<(), HistoryStoreError> {
        let called = self.call();
        if let Some(meanwhile) = self.during_put.lock().unwrap().take() {
            meanwhile();
        }
        let stored = if called.is_ok() {
            entries.len()
        } else {
            entries.len() / 2
        };
        let mut shelf = self.shelf.lock().unwrap();
        for entry in &entries[..stored] {
            shelf.entries.retain(|_, held| held.name != entry.name);
            let at = shelf.next;
            shelf.next += 1;
            shelf.entries.insert(at, entry.clone());
        }
        called
    }

    fn remove(&self, names: &[EntryName]) -> Result<(), HistoryStoreError> {
        let meanwhile = self.before_remove.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        self.call()?;
        let names: BTreeSet<_> = names.iter().collect();
        let mut shelf = self.shelf.lock().unwrap();
        shelf.entries.retain(|_, held| !names.contains(&held.name));
        Ok(())
    }

    fn changes(&self, since: Option<&[u8]>) -> Result<Changes, HistoryStoreError> {
        self.call()?;
        let since = since.map_or(0, |bytes| u64::from_be_bytes(bytes.try_into().unwrap()));
        let shelf = self.shelf.lock().unwrap();
        let mut page = shelf.entries.range(since..);
        let entries: Vec<_> = page.by_ref().take(7).collect();
        let cursor = entries.last().map_or(since, |(at, _)| *at + 1);
        Ok(Changes {
            entries: entries
                .into_iter()
                .map(|(_, entry)| entry.clone())
                .collect(),
            cursor: cursor.to_be_bytes().to_vec(),
            more: page.next().is_some(),
        })
    }

    fn put_media(&self, id: &MediaId, sealed: &[u8]) -> Result<(), HistoryStoreError> {
        self.call()?;
        let mut shelf = self.shelf.lock().unwrap();
        shelf.media.insert(*id, sealed.to_vec());
        Ok(())
    }

    fn media(&self, id: &MediaId) -> Result<Option<Vec<u8>>, HistoryStoreError> {
        self.call()?;
        Ok(self.shelf.lock().unwrap().media.get(id).cloned())
    }

    fn remove_media(&self, ids: &[MediaId]) -> Result<(), HistoryStoreError> {
        self.call()?;
        let mut shelf = self.shelf.lock().unwrap();
        for id in ids {
            shelf.media.remove(id);
        }
        Ok(())
    }

    fn clear(&self) -> Result<(), HistoryStoreError> {
        self.call()?;
        let mut shelf = self.shelf.lock().unwrap();
        shelf.entries.clear();
        shelf.media.clear();
        Ok(())
    }

    fn recovery_copies(&self) -> Result<Vec<RecoveryCopy>, HistoryStoreError> {
        self.call()?;
        Ok(self.copies())
    }

    fn put_recovery_copy(&self, copy: &RecoveryCopy) -> Result<(), HistoryStoreError> {
        self.call()?;
        let mut shelf = self.shelf.lock().unwrap();
        shelf.copies.insert(copy.name, copy.bytes.clone());
        self.ever.lock().unwrap().push(copy.clone());
        Ok(())
    }

    fn remove_recovery_copies(&self, names: &[[u8; 16]]) -> Result<(), HistoryStoreError> {
        self.call()?;
        let mut shelf = self.shelf.lock().unwrap();
        shelf.copies.retain(|name, _| !names.contains(name));
        Ok(())
    }
}

/// One device's view of a synced key store. What another device adds or
/// removes shows after `arrive`.
#[derive(Clone, Default)]
pub(crate) struct MemoryKeys {
    shared: Arc<Mutex<Vec<HistoryKey>>>,
    here: Arc<Mutex<Vec<HistoryKey>>>,
    shared_setups: Arc<Mutex<Vec<RecoverySetup>>>,
    setups_here: Arc<Mutex<Vec<RecoverySetup>>>,
}

impl MemoryKeys {
    pub(crate) fn on_another_device(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            shared_setups: self.shared_setups.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn arrive(&self) {
        self.keys_arrive();
        *self.setups_here.lock().unwrap() = self.shared_setups.lock().unwrap().clone();
    }

    /// The history keys come before what else another device stored.
    pub(crate) fn keys_arrive(&self) {
        *self.here.lock().unwrap() = self.shared.lock().unwrap().clone();
    }
}

impl HistoryKeys for MemoryKeys {
    fn all(&self) -> Result<Vec<HistoryKey>, HistoryStoreError> {
        Ok(self.here.lock().unwrap().clone())
    }

    fn add(&self, key: &HistoryKey) -> Result<(), HistoryStoreError> {
        for keys in [&self.shared, &self.here] {
            let mut keys = keys.lock().unwrap();
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        Ok(())
    }

    fn remove(&self, id: HistoryKeyId) -> Result<(), HistoryStoreError> {
        for keys in [&self.shared, &self.here] {
            keys.lock().unwrap().retain(|key| key.id() != id);
        }
        Ok(())
    }

    fn recovery(&self) -> Result<Vec<RecoverySetup>, HistoryStoreError> {
        Ok(self.setups_here.lock().unwrap().clone())
    }

    fn add_recovery(&self, setup: &RecoverySetup) -> Result<(), HistoryStoreError> {
        for setups in [&self.shared_setups, &self.setups_here] {
            let mut setups = setups.lock().unwrap();
            if !setups.contains(setup) {
                setups.push(setup.clone());
            }
        }
        Ok(())
    }

    fn remove_recovery(&self, id: [u8; 16]) -> Result<(), HistoryStoreError> {
        for setups in [&self.shared_setups, &self.setups_here] {
            setups.lock().unwrap().retain(|setup| setup.id() != id);
        }
        Ok(())
    }
}
