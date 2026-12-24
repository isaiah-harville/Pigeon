// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A person's history store and key store, which outlive their phones.

use std::collections::BTreeMap;
use std::sync::Mutex;

use pigeon_client::history::{
    Changes, EntryName, HistoryBody, HistoryKey, HistoryKeyId, HistoryKeys, HistoryMessage,
    HistoryStore, HistoryStoreError, MediaId, RecoveryCopy, RecoverySetup, SealedEntry,
};

use crate::Peer;

/// What outlives a phone: the person's synced keys and sealed entries.
#[derive(Default)]
pub struct Cloud {
    keys: Mutex<Vec<HistoryKey>>,
    setups: Mutex<Vec<RecoverySetup>>,
    entries: Mutex<BTreeMap<EntryName, SealedEntry>>,
    media: Mutex<BTreeMap<MediaId, Vec<u8>>>,
    copies: Mutex<BTreeMap<[u8; 16], Vec<u8>>>,
}

impl HistoryKeys for Cloud {
    fn all(&self) -> Result<Vec<HistoryKey>, HistoryStoreError> {
        Ok(self.keys.lock().unwrap().clone())
    }

    fn add(&self, key: &HistoryKey) -> Result<(), HistoryStoreError> {
        self.keys.lock().unwrap().push(key.clone());
        Ok(())
    }

    fn remove(&self, id: HistoryKeyId) -> Result<(), HistoryStoreError> {
        self.keys.lock().unwrap().retain(|key| key.id() != id);
        Ok(())
    }

    fn recovery(&self) -> Result<Vec<RecoverySetup>, HistoryStoreError> {
        Ok(self.setups.lock().unwrap().clone())
    }

    fn add_recovery(&self, setup: &RecoverySetup) -> Result<(), HistoryStoreError> {
        self.setups.lock().unwrap().push(setup.clone());
        Ok(())
    }

    fn remove_recovery(&self, id: [u8; 16]) -> Result<(), HistoryStoreError> {
        self.setups.lock().unwrap().retain(|setup| setup.id() != id);
        Ok(())
    }
}

impl HistoryStore for Cloud {
    fn owner(&self) -> Result<Vec<u8>, HistoryStoreError> {
        Ok(b"Bob".to_vec())
    }

    fn restore(&self) -> Result<(), HistoryStoreError> {
        Ok(())
    }

    fn put(&self, entries: &[SealedEntry]) -> Result<(), HistoryStoreError> {
        let mut held = self.entries.lock().unwrap();
        held.extend(entries.iter().map(|entry| (entry.name, entry.clone())));
        Ok(())
    }

    fn remove(&self, names: &[EntryName]) -> Result<(), HistoryStoreError> {
        let mut held = self.entries.lock().unwrap();
        held.retain(|name, _| !names.contains(name));
        Ok(())
    }

    /// Everything each time, which a store may do.
    fn changes(&self, _: Option<&[u8]>) -> Result<Changes, HistoryStoreError> {
        Ok(Changes {
            entries: self.entries.lock().unwrap().values().cloned().collect(),
            ..Changes::default()
        })
    }

    fn put_media(&self, id: &MediaId, sealed: &[u8]) -> Result<(), HistoryStoreError> {
        self.media.lock().unwrap().insert(*id, sealed.to_vec());
        Ok(())
    }

    fn media(&self, id: &MediaId) -> Result<Option<Vec<u8>>, HistoryStoreError> {
        Ok(self.media.lock().unwrap().get(id).cloned())
    }

    fn remove_media(&self, ids: &[MediaId]) -> Result<(), HistoryStoreError> {
        let mut held = self.media.lock().unwrap();
        held.retain(|id, _| !ids.contains(id));
        Ok(())
    }

    fn clear(&self) -> Result<(), HistoryStoreError> {
        self.entries.lock().unwrap().clear();
        self.media.lock().unwrap().clear();
        Ok(())
    }

    fn recovery_copies(&self) -> Result<Vec<RecoveryCopy>, HistoryStoreError> {
        let held = self.copies.lock().unwrap();
        let copy = |(name, bytes): (&[u8; 16], &Vec<u8>)| RecoveryCopy {
            name: *name,
            bytes: bytes.clone(),
        };
        Ok(held.iter().map(copy).collect())
    }

    fn put_recovery_copy(&self, copy: &RecoveryCopy) -> Result<(), HistoryStoreError> {
        let mut held = self.copies.lock().unwrap();
        held.insert(copy.name, copy.bytes.clone());
        Ok(())
    }

    fn remove_recovery_copies(&self, names: &[[u8; 16]]) -> Result<(), HistoryStoreError> {
        let mut held = self.copies.lock().unwrap();
        held.retain(|name, _| !names.contains(name));
        Ok(())
    }
}

/// The one chat a phone has, with Alice.
pub fn shown(peer: &Peer) -> Vec<HistoryMessage> {
    let client = peer.client();
    let history = client.history().expect("history is on");
    let chats = history.conversations().expect("list the chats");
    assert_eq!(chats.len(), 1, "one chat with Alice");
    history.messages(&chats[0], None, 50).expect("read history")
}

pub fn text(message: &HistoryMessage) -> &str {
    match &message.body {
        HistoryBody::Text { text, .. } => text,
        HistoryBody::Deleted => "(deleted)",
        _ => "(notice)",
    }
}
