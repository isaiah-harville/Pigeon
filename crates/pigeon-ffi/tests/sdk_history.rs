// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History across the SDK seam, with stores in memory.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_core::{wire_proto as proto, AttachmentPointer, AttachmentSealer};
use pigeon_ffi::sdk::history::{
    HistoryBody, HistoryChanges, HistoryConversation, HistoryEntry, HistoryKeyStore, HistoryOption,
    HistoryOrigin, HistoryPerson, HistoryStoreAnswer, HistoryStoreCall, HistoryStoreError,
    HistoryStoreHandler, HistoryStoreRequest, HistorySyncState,
};
use pigeon_ffi::sdk::{Attachment, MessagingClient, MessagingConfig, MessagingError};
use prost::Message;
use tempfile::TempDir;
use tokio::sync::Notify;

#[derive(Default)]
struct Keys(Mutex<BTreeMap<Vec<u8>, Vec<u8>>>);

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
struct Cloud {
    owner: Mutex<Vec<u8>>,
    entries: Mutex<Vec<HistoryEntry>>,
    media: Mutex<BTreeMap<Vec<u8>, Vec<u8>>>,
    failure: Mutex<Option<HistoryStoreError>>,
    stalls: AtomicBool,
    stalled: Mutex<Vec<Arc<HistoryStoreRequest>>>,
    reached: Notify,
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
            Call::Owner | Call::Restore | Call::RemoveMedia { .. } => {}
        }
        Ok(HistoryStoreAnswer::Done)
    }
}

struct World {
    home: TempDir,
    keys: Arc<Keys>,
    cloud: Arc<Cloud>,
}

impl World {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            keys: Arc::default(),
            cloud: Arc::default(),
        }
    }

    fn config(&self, name: &str) -> MessagingConfig {
        MessagingConfig {
            storage_dir: self.home.path().join(name).to_string_lossy().into_owned(),
            passphrase: "a passphrase".into(),
            relay_ca_file: None,
        }
    }

    fn device(&self, name: &str, keys: &Arc<Keys>) -> Arc<MessagingClient> {
        let relays = vec!["wss://relay.invalid/ws".into()];
        let client = MessagingClient::create(self.config(name), name.into(), relays).unwrap();
        client
            .use_shared_history(keys.clone(), self.cloud.clone())
            .unwrap();
        client
    }

    fn phone(&self) -> Arc<MessagingClient> {
        self.device("phone", &self.keys)
    }

    /// Someone for the phone to write to.
    fn bob(&self, phone: &MessagingClient) -> String {
        let bob = self.device("Bob", &Arc::default());
        let card = bob.card_qr_payload().unwrap();
        phone.add_contact(card, true).unwrap().member_id
    }
}

fn chat(member_id: &str) -> HistoryConversation {
    HistoryConversation::Direct {
        person: HistoryPerson::Device {
            member_id: member_id.into(),
        },
    }
}

fn lines(client: &MessagingClient, member_id: &str) -> Vec<String> {
    let messages = client.history_messages(chat(member_id), None, 50).unwrap();
    messages
        .into_iter()
        .map(|message| match message.body {
            HistoryBody::Text { text, .. } => text,
            _ => panic!("not a text"),
        })
        .collect()
}

#[tokio::test]
async fn a_second_device_reads_searches_and_deletes_what_the_first_one_sent() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    for text in ["one", "two", "three"] {
        phone.send_text(bob.clone(), text.into(), None).unwrap();
    }
    let done = phone.sync_history().await.unwrap();
    assert_eq!(done.state, HistorySyncState::Current);

    let tablet = world.device("tablet", &world.keys);
    assert!(tablet.sync_history().await.unwrap().imported >= 3);
    assert_eq!(tablet.history_conversations().unwrap(), [chat(&bob)]);
    assert_eq!(lines(&tablet, &bob), ["one", "two", "three"]);
    let newest = tablet.history_messages(chat(&bob), None, 1).unwrap();
    assert!(newest[0].mine);
    assert_eq!(newest[0].origin, HistoryOrigin::Store);
    let before = Some(newest[0].position.clone());
    let older = tablet.history_messages(chat(&bob), before, 1).unwrap();
    let found = tablet.search_history("TWO".into(), None, None, 5).unwrap();
    assert!(found.messages[0] == older[0]);
    assert_eq!(tablet.history_contacts().unwrap()[0].name, "Bob");

    tablet
        .delete_history_message(older[0].message.clone())
        .unwrap();
    tablet.sync_history().await.unwrap();
    phone.sync_history().await.unwrap();
    assert_eq!(lines(&phone, &bob), ["one", "three"]);
}

#[tokio::test]
async fn what_the_store_cannot_do_is_a_state_and_not_an_error() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    phone.send_text(bob.clone(), "one".into(), None).unwrap();
    phone.sync_history().await.unwrap();

    let without_keys = world.device("tablet", &Arc::default());
    let done = without_keys.sync_history().await.unwrap();
    assert_eq!(done.state, HistorySyncState::WaitingForKeys);

    for (failure, state) in [
        (HistoryStoreError::Full, HistorySyncState::Full),
        (HistoryStoreError::SignedOut, HistorySyncState::SignedOut),
        (
            HistoryStoreError::Busy { retry_after_ms: 5 },
            HistorySyncState::Busy { retry_after_ms: 5 },
        ),
        (HistoryStoreError::Erased, HistorySyncState::Erased),
    ] {
        *world.cloud.failure.lock().unwrap() = Some(failure);
        assert_eq!(phone.sync_history().await.unwrap().state, state);
    }
    phone.restart_history_store().await.unwrap();
    let done = phone.sync_history().await.unwrap();
    assert_eq!(done.state, HistorySyncState::Current);

    *world.cloud.owner.lock().unwrap() = b"someone else".to_vec();
    let done = phone.sync_history().await.unwrap();
    assert_eq!(done.state, HistorySyncState::OtherAccount);
    assert!(matches!(
        phone.rotate_history_key().await,
        Err(MessagingError::Refused { .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_never_answers_holds_up_neither_messages_nor_close() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    world.cloud.stalls.store(true, Ordering::SeqCst);
    let syncing = tokio::spawn({
        let phone = phone.clone();
        async move { phone.sync_history().await }
    });
    world.cloud.reached.notified().await;

    let (sender, contact) = (phone.clone(), bob.clone());
    let sent = tokio::task::spawn_blocking(move || {
        sender.send_text(contact, "meanwhile".into(), None).unwrap();
        sender.close();
    });
    tokio::time::timeout(Duration::from_secs(20), sent)
        .await
        .expect("sent and closed")
        .unwrap();
    assert!(matches!(
        syncing.await.unwrap(),
        Err(MessagingError::Closed)
    ));
    let asked = world.cloud.stalled.lock().unwrap().pop().unwrap();
    asked.abandoned().await;
    asked.answer(HistoryStoreAnswer::Done);
    let phone = MessagingClient::open(world.config("phone")).unwrap();
    phone.use_history(HistoryOption::ThisDevice).unwrap();
    assert_eq!(lines(&phone, &bob), ["meanwhile"]);
}

#[tokio::test]
async fn a_kept_file_reaches_the_other_device() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    let bytes = vec![7; 40_000];
    let photo = world.home.path().join("photo.jpg");
    std::fs::write(&photo, &bytes).unwrap();
    phone
        .send_message(
            bob.clone(),
            String::new(),
            vec![attachment(&bytes)],
            None,
            None,
            None,
        )
        .unwrap();
    let message = phone.history_messages(chat(&bob), None, 1).unwrap()[0]
        .message
        .clone();
    let path = |name: &str| world.home.path().join(name).to_string_lossy().into_owned();
    phone
        .keep_history_attachment(message.clone(), 0, path("photo.jpg"))
        .await
        .unwrap();
    phone.sync_history().await.unwrap();

    let tablet = world.device("tablet", &world.keys);
    tablet.sync_history().await.unwrap();
    tablet
        .fetch_history_attachment(message.clone(), 0, path("copy.jpg"))
        .await
        .unwrap();
    assert_eq!(std::fs::read(path("copy.jpg")).unwrap(), bytes);
    let missing = tablet
        .fetch_history_attachment(message, 1, path("none.jpg"))
        .await;
    assert!(matches!(missing, Err(MessagingError::Unknown { .. })));
    assert!(!std::path::Path::new(&path("none.jpg")).exists());
}

/// What an upload would have returned.
fn attachment(bytes: &[u8]) -> Attachment {
    let sealer = AttachmentSealer::new(bytes.len() as u64).unwrap();
    let (locator, _) = sealer.seal(0, bytes).unwrap();
    let pointer = proto::AttachmentPointer {
        relay_url: "wss://relay.invalid/ws".into(),
        chunk_locators: vec![locator.to_vec()],
        key: sealer.key().to_vec(),
        size: bytes.len() as u64,
        media_type: "image/jpeg".into(),
        ..Default::default()
    };
    AttachmentPointer::from_proto(&pointer).unwrap();
    Attachment {
        media_type: pointer.media_type.clone(),
        file_name: None,
        size: pointer.size,
        width: 0,
        height: 0,
        duration_ms: 0,
        thumbnail: Vec::new(),
        pointer: pointer.encode_to_vec(),
    }
}

#[test]
fn without_history_every_call_says_to_turn_it_on() {
    let world = World::new();
    let relays = vec!["wss://relay.invalid/ws".into()];
    let client = MessagingClient::create(world.config("a"), "a".into(), relays).unwrap();
    let refused = client.history_conversations();
    assert!(matches!(refused, Err(MessagingError::Refused { .. })));
    let odd = client.history_messages(chat("not hex"), None, 1);
    assert!(matches!(odd, Err(MessagingError::Invalid { .. })));
}

#[test]
fn approving_a_device_says_what_is_wrong() {
    let world = World::new();
    let relays = vec!["wss://relay.invalid/ws".into()];
    let client = MessagingClient::create(world.config("a"), "a".into(), relays).unwrap();
    let ask = || client.ask_for_old_messages("Tablet".into(), "Tablet".into());
    assert!(matches!(ask(), Err(MessagingError::Refused { .. })));

    client.use_history(HistoryOption::ThisDevice).unwrap();
    ask().unwrap();
    assert_eq!(client.history_codes().unwrap(), []);
    assert_eq!(client.pending_approvals().unwrap(), []);
    assert_eq!(client.history_transfers().unwrap(), []);
    let approved = client.approve_history("not hex".into(), "1000".into());
    assert!(matches!(approved, Err(MessagingError::Invalid { .. })));
    let approved = client.approve_history(client.member_id(), "1000".into());
    assert!(matches!(approved, Err(MessagingError::Refused { .. })));
    let declined = client.decline_history(client.member_id());
    assert!(matches!(declined, Err(MessagingError::Refused { .. })));
}
