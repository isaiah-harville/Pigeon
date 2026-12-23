// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A person's devices, a store, and a key store, all in memory apart from each
//! device's own database.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use pigeon_core::{MemberId, PersonId};
use tempfile::TempDir;

use super::record::{Author, Observed};
use super::*;
use crate::attachment::Attachment;

mod deleting;
mod handover;
mod hostile_store;
mod joining;
mod kept_attachments;
mod keys;
mod late;
mod late_schedules;
mod people;
mod plaintext;
mod reading;
mod reused_ids;
mod scale;
mod schedules;
mod sealing;
mod stores;
mod takeover;
mod told;
mod waiting;

pub(super) const START: i64 = 1_760_000_000_000;
pub(super) const MINUTE: i64 = 60_000;

pub(super) fn member(byte: u8) -> MemberId {
    MemberId::from_bytes(&[byte; 48]).unwrap()
}

pub(super) const ALICE: u8 = 0xa1;
pub(super) const BOB: u8 = 0xb0;

pub(super) fn chat_with(byte: u8) -> Conversation {
    Conversation::Direct(PersonId::Device(member(byte)))
}

pub(super) fn text_content(text: &str) -> Content {
    Content::Text {
        text: text.into(),
        reply: None,
        link_preview: None,
        preview_image: None,
        attachments: Vec::new(),
    }
}

#[derive(Default)]
struct Shelf {
    /// Newest put last. An entry keeps the place of its last put.
    entries: BTreeMap<u64, SealedEntry>,
    media: BTreeMap<MediaId, Vec<u8>>,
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

    /// How many entries were ever written.
    pub(super) fn writes(&self) -> u64 {
        self.shelf.lock().unwrap().next
    }

    pub(super) fn media_ids(&self) -> Vec<MediaId> {
        self.shelf.lock().unwrap().media.keys().copied().collect()
    }

    pub(super) fn replace(&self, entries: Vec<SealedEntry>) {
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
}

/// One device's view of a synced key store. What another device adds or
/// removes shows after `arrive`.
#[derive(Clone, Default)]
pub(crate) struct MemoryKeys {
    shared: Arc<Mutex<Vec<HistoryKey>>>,
    here: Arc<Mutex<Vec<HistoryKey>>>,
}

impl MemoryKeys {
    pub(crate) fn on_another_device(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            here: Arc::default(),
        }
    }

    pub(crate) fn arrive(&self) {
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
}

/// One of the person's devices.
pub(super) struct Device {
    pub(super) history: History,
    me: MemberId,
    pub(super) keys: MemoryKeys,
    pub(super) store: MemoryStore,
    pub(super) now: i64,
    pub(super) path: PathBuf,
    pub(super) dir: TempDir,
}

impl Device {
    /// The person's first device.
    pub(super) fn first() -> Self {
        Self::open(MemoryKeys::default(), MemoryStore::default(), 1)
    }

    /// Another device of the same person. It has every key at once.
    pub(super) fn beside(other: &Self, id: u8) -> Self {
        let keys = other.keys.on_another_device();
        let device = Self::open(keys, other.store.clone(), id);
        device.keys.arrive();
        device
    }

    fn open(keys: MemoryKeys, store: MemoryStore, id: u8) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite3");
        let history = History::open_at(&path, &[id; 32]).unwrap();
        history
            .db
            .execute_batch("PRAGMA synchronous = OFF")
            .unwrap();
        Self {
            history,
            me: member(id),
            keys,
            store,
            now: START,
            path,
            dir,
        }
    }

    pub(super) fn me(&self) -> MemberId {
        self.me
    }

    pub(super) fn author(&self, device: MemberId) -> Author {
        Author {
            device,
            is_me: device == self.me,
            group_person: None,
        }
    }

    pub(super) fn observe(&mut self, observed: Observed) {
        self.now += 1_000;
        self.history.record(vec![observed], None, self.now).unwrap();
    }

    /// `from` sent `text` in the 1:1 chat with `chat`.
    pub(super) fn gets(&mut self, chat: u8, from: MemberId, id: &str, text: &str) -> MessageRef {
        self.gets_content(chat_with(chat), from, id, text_content(text));
        MessageRef::direct(from, id)
    }

    pub(super) fn gets_content(
        &mut self,
        conversation: Conversation,
        from: MemberId,
        id: &str,
        content: Content,
    ) {
        let by = self.author(from);
        self.observe(Observed::Message {
            conversation,
            by,
            id: id.into(),
            sent_at_ms: 0,
            content,
        });
    }

    pub(super) fn gets_edit(
        &mut self,
        chat: u8,
        from: MemberId,
        edit_id: &str,
        id: &str,
        text: &str,
    ) {
        let by = self.author(from);
        self.observe(Observed::Edit {
            conversation: chat_with(chat),
            by,
            edit_id: edit_id.into(),
            message_id: id.into(),
            text: text.into(),
        });
    }

    pub(super) fn gets_deletion(&mut self, chat: u8, from: MemberId, id: &str) {
        let by = self.author(from);
        self.observe(Observed::Deletion {
            conversation: chat_with(chat),
            by,
            message_id: id.into(),
        });
    }

    pub(super) fn try_sync(&mut self) -> Result<HistorySync, HistoryError> {
        let now = self.now;
        self.syncer().sync(now)
    }

    pub(super) fn syncer(&mut self) -> Syncer<'_, History> {
        Syncer {
            lent: &mut self.history,
            keys: &self.keys,
            store: &self.store,
        }
    }

    pub(super) fn rotate(&mut self) -> Result<HistoryKeyId, HistoryError> {
        let now = self.now;
        self.syncer().rotate_key(now)
    }

    pub(super) fn sync(&mut self) -> HistorySync {
        self.try_sync().unwrap()
    }

    pub(super) fn chat(&self, chat: u8) -> Vec<HistoryMessage> {
        self.history
            .messages(&chat_with(chat), None, 1_000)
            .unwrap()
    }

    /// The chat as lines of text, with `-` for a deletion notice.
    pub(super) fn lines(&self, chat: u8) -> Vec<String> {
        self.chat(chat).iter().map(line).collect()
    }
}

pub(super) fn line(message: &HistoryMessage) -> String {
    match &message.body {
        HistoryBody::Text { text, .. } => text.clone(),
        HistoryBody::Deleted => "-".into(),
        other => match other {
            HistoryBody::Screenshot => "screenshot".into(),
            _ => "relays".into(),
        },
    }
}

/// Records that `from` sent each of `texts`, a minute apart and up to now.
pub(crate) fn fill(
    history: &mut History,
    conversation: Conversation,
    from: MemberId,
    texts: &[String],
) {
    let start = crate::client::now_ms() - 60_000 * (texts.len() as i64 + 1);
    for (n, text) in texts.iter().enumerate() {
        let message = Observed::Message {
            conversation,
            by: Author {
                device: from,
                is_me: false,
                group_person: None,
            },
            id: format!("filled-{n}"),
            sent_at_ms: 0,
            content: text_content(text),
        };
        let at = start + 60_000 * n as i64;
        history.record(vec![message], None, at).unwrap();
    }
}

/// Moves the time a message was recorded back by `by_ms`.
pub(crate) fn record_earlier(history: &mut History, message: &MessageRef, by_ms: i64) {
    let id = message.fact_id();
    let mut held = history.rows().get(id).unwrap().expect("a message");
    let fact::HistoryFact::Message(message) = &mut held.fact else {
        panic!("not a message");
    };
    message.recorded_at_ms -= by_ms;
    history.rows().put(&held).unwrap();
}

/// Syncs every device until no sync changes anything.
pub(super) fn settle(devices: &mut [Device]) {
    for _ in 0..12 {
        let before = devices[0].store.entries();
        for device in devices.iter_mut() {
            device.keys.arrive();
            while device.sync().more {}
        }
        if devices[0].store.entries() == before {
            return;
        }
    }
    panic!("the devices never stopped writing");
}

pub(crate) fn relay_attachment(name: &str, bytes: &[u8]) -> Attachment {
    let sealer = pigeon_core::AttachmentSealer::new(bytes.len() as u64).unwrap();
    let locators = bytes
        .chunks(pigeon_core::CHUNK_BYTES)
        .enumerate()
        .map(|(index, chunk)| sealer.seal(index, chunk).unwrap().0.to_vec())
        .collect();
    let pointer = pigeon_core::wire_proto::AttachmentPointer {
        relay_url: "wss://relay.example/ws".into(),
        chunk_locators: locators,
        key: sealer.key().to_vec(),
        size: bytes.len() as u64,
        media_type: "image/jpeg".into(),
        file_name: name.into(),
        ..Default::default()
    };
    Attachment::of(pigeon_core::AttachmentPointer::from_proto(&pointer).unwrap())
}
