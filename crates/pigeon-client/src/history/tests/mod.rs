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

pub(crate) use memory::{MemoryKeys, MemoryStore};

mod deleting;
mod emptying;
mod handover;
mod hostile_store;
mod importing;
mod joining;
mod kept_attachments;
mod keys;
mod late;
mod late_schedules;
mod memory;
mod notes;
mod people;
mod plaintext;
mod reading;
mod recovery;
mod recovery_backups;
mod recovery_changes;
mod recovery_faults;
mod recovery_schedules;
mod recovery_wipes;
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

/// One of the person's devices.
pub(super) struct Device {
    pub(super) history: History,
    me: MemberId,
    pub(super) keys: MemoryKeys,
    /// Whether it shares its history keys through `keys`.
    pub(super) shares_keys: bool,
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
            shares_keys: true,
            store,
            now: START,
            path,
            dir,
        }
    }

    /// The device stops and starts again.
    pub(super) fn restart(&mut self) {
        self.history = History::open_at(&self.path, &[self.me.as_bytes()[0]; 32]).unwrap();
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
        {
            let mut latest = self.store.latest.lock().unwrap();
            *latest = now.max(*latest);
        }
        self.syncer().sync(now)
    }

    pub(super) fn syncer(&mut self) -> Syncer<'_, History> {
        Syncer {
            lent: &mut self.history,
            keys: if self.shares_keys {
                KeyRing::Shared(&self.keys)
            } else {
                KeyRing::Own
            },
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
        let before = (devices[0].store.entries(), devices[0].store.copies());
        for device in devices.iter_mut() {
            device.keys.arrive();
            while device.sync().more {}
        }
        if (devices[0].store.entries(), devices[0].store.copies()) == before {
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
