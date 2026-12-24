// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A user's devices, with a history store and a key store in memory.

#![allow(dead_code, reason = "each test binary uses a part of it")]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use pigeon_ffi::sdk::history::{
    HistoryBody, HistoryChanges, HistoryConversation, HistoryEntry, HistoryKeyStore, HistoryPerson,
    HistoryStoreAnswer, HistoryStoreCall, HistoryStoreError, HistoryStoreHandler,
    HistoryStoreRequest, RecoveryCopy,
};
use pigeon_ffi::sdk::{MessagingClient, MessagingConfig};
use tempfile::TempDir;
use tokio::sync::Notify;

#[derive(Default)]
pub struct Keys(pub Mutex<BTreeMap<Vec<u8>, Vec<u8>>>);

impl HistoryKeyStore for Keys {
    fn all_keys(&self) -> Result<Vec<Vec<u8>>, HistoryStoreError> {
        Ok(self.0.lock().unwrap().values().cloned().collect())
    }

    fn add_key(&self, id: Vec<u8>, key: Vec<u8>) -> Result<(), HistoryStoreError> {
        self.0.lock().unwrap().insert(id, key);
        Ok(())
    }

    fn remove_key(&self, id: Vec<u8>) -> Result<(), HistoryStoreError> {
        self.0.lock().unwrap().remove(&id);
        Ok(())
    }
}

#[derive(Default)]
pub struct Cloud {
    pub owner: Mutex<Vec<u8>>,
    pub entries: Mutex<Vec<HistoryEntry>>,
    pub media: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
    pub copies: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
    pub failure: Mutex<Option<HistoryStoreError>>,
    pub stalls: AtomicBool,
    pub stalled: Mutex<Vec<Arc<HistoryStoreRequest>>>,
    pub reached: Notify,
}

impl HistoryStoreHandler for Cloud {
    fn begin(&self, request: Arc<HistoryStoreRequest>) {
        if self.stalls.load(Ordering::SeqCst) {
            self.stalled.lock().unwrap().push(request);
            self.reached.notify_one();
            return;
        }
        match self.serve(request.call()) {
            Ok(answer) => request.answer(answer),
            Err(error) => request.fail(error),
        }
    }
}

impl Cloud {
    fn serve(&self, call: HistoryStoreCall) -> Result<HistoryStoreAnswer, HistoryStoreError> {
        use HistoryStoreCall as Call;
        let mut entries = self.entries.lock().unwrap();
        let mut failure = self.failure.lock().unwrap();
        match call {
            Call::Owner => {
                let owner = self.owner.lock().unwrap().clone();
                return Ok(HistoryStoreAnswer::Owner { owner });
            }
            Call::Restore => *failure = None,
            _ => failure.clone().map_or(Ok(()), Err)?,
        }
        match call {
            Call::Put { entries: new } => entries.extend(new),
            Call::Remove { names } => entries.retain(|entry| !names.contains(&entry.name)),
            Call::Changes { .. } => {
                let changes = HistoryChanges {
                    entries: entries.clone(),
                    cursor: vec![1],
                    more: false,
                };
                return Ok(HistoryStoreAnswer::Changes { changes });
            }
            Call::PutMedia { id, sealed } => {
                self.media.lock().unwrap().insert(id, sealed);
            }
            Call::Media { id } => {
                let sealed = self.media.lock().unwrap().get(&id).cloned();
                return Ok(HistoryStoreAnswer::Media { sealed });
            }
            Call::Clear => entries.clear(),
            Call::RecoveryCopies => {
                let copies = self.copies.lock().unwrap();
                let copies = copies.iter().map(|(name, bytes)| RecoveryCopy {
                    name: name.clone(),
                    bytes: bytes.clone(),
                });
                return Ok(HistoryStoreAnswer::RecoveryCopies {
                    copies: copies.collect(),
                });
            }
            Call::PutRecoveryCopy { copy } => {
                self.copies.lock().unwrap().insert(copy.name, copy.bytes);
            }
            Call::RemoveRecoveryCopies { names } => {
                let mut copies = self.copies.lock().unwrap();
                copies.retain(|name, _| !names.contains(name));
            }
            Call::Owner | Call::Restore | Call::RemoveMedia { .. } => {}
        }
        Ok(HistoryStoreAnswer::Done)
    }
}

pub struct World {
    pub home: TempDir,
    pub keys: Arc<Keys>,
    pub cloud: Arc<Cloud>,
}

impl World {
    pub fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            keys: Arc::default(),
            cloud: Arc::default(),
        }
    }

    pub fn config(&self, name: &str) -> MessagingConfig {
        MessagingConfig {
            storage_dir: self.home.path().join(name).to_string_lossy().into_owned(),
            passphrase: "a passphrase".into(),
            relay_ca_file: None,
        }
    }

    pub fn device(&self, name: &str, keys: &Arc<Keys>) -> Arc<MessagingClient> {
        let relays = vec!["wss://relay.invalid/ws".into()];
        let client = MessagingClient::create(self.config(name), name.into(), relays).unwrap();
        client
            .use_shared_history(keys.clone(), self.cloud.clone())
            .unwrap();
        client
    }

    pub fn phone(&self) -> Arc<MessagingClient> {
        self.device("phone", &self.keys)
    }

    /// Someone for the phone to write to.
    pub fn bob(&self, phone: &MessagingClient) -> String {
        let bob = self.device("Bob", &Arc::default());
        let card = bob.card_qr_payload().unwrap();
        phone.add_contact(card, true).unwrap().member_id
    }
}

pub fn chat(member_id: &str) -> HistoryConversation {
    HistoryConversation::Direct {
        person: HistoryPerson::Device {
            member_id: member_id.into(),
        },
    }
}

pub fn lines(client: &MessagingClient, member_id: &str) -> Vec<String> {
    let messages = client.history_messages(chat(member_id), None, 50).unwrap();
    messages
        .into_iter()
        .map(|message| match message.body {
            HistoryBody::Text { text, .. } => text,
            _ => panic!("not a text"),
        })
        .collect()
}
