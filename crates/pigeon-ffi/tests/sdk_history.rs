// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History across the SDK seam, with stores in memory.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use pigeon_core::{AttachmentPointer, AttachmentSealer, wire_proto as proto};
use pigeon_ffi::sdk::history::{
    HistoryImport, HistoryNote, HistoryOption, HistoryOrigin, HistoryStoreAnswer,
    HistoryStoreError, HistorySyncState, ImportedMessage, erase_message_history,
};
use pigeon_ffi::sdk::{Attachment, MessagingClient, MessagingError};
use prost::Message;

mod history_world;
use history_world::*;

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
    phone.empty_history_store().await.unwrap();

    *world.cloud.owner.lock().unwrap() = b"someone else".to_vec();
    let done = phone.sync_history().await.unwrap();
    assert_eq!(done.state, HistorySyncState::OtherAccount);
    assert!(matches!(
        phone.rotate_history_key().await,
        Err(MessagingError::Refused { .. })
    ));
    assert!(matches!(
        phone.empty_history_store().await,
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

#[test]
fn a_history_read_back_can_be_imported_with_its_notes() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    let photo = vec![attachment(&[7; 40])];
    phone
        .send_message(bob.clone(), "one".into(), photo, None, None, None)
        .unwrap();
    let note = HistoryNote {
        conversation: chat(&bob),
        id: "one".into(),
        bytes: b"delivered".to_vec(),
    };
    phone
        .change_history_notes(vec![note.clone()], Vec::new())
        .unwrap();
    let kept = phone.history_messages(chat(&bob), None, 9).unwrap();
    let import = HistoryImport {
        messages: kept
            .iter()
            .cloned()
            .map(|kept| ImportedMessage {
                message: kept.message,
                conversation: kept.conversation,
                mine: kept.mine,
                recorded_at_ms: kept.recorded_at_ms,
                sent_at_ms: kept.sent_at_ms,
                body: kept.body,
                reactions: kept.reactions,
            })
            .collect(),
        removed: Vec::new(),
        ephemeral: vec![chat(&bob)],
        notes: vec![note.clone()],
    };
    let erase = || erase_message_history(world.config("phone").storage_dir);
    assert!(matches!(erase(), Err(MessagingError::Busy)));
    phone.close();
    erase().unwrap();

    let phone = MessagingClient::open(world.config("phone")).unwrap();
    phone.use_history(HistoryOption::ThisDevice).unwrap();
    assert!(lines(&phone, &bob).is_empty() && phone.history_notes().unwrap().is_empty());
    phone.import_history(import).unwrap();
    let read = phone.history_messages(chat(&bob), None, 9).unwrap();
    assert_eq!(read.len(), 1);
    assert!(read[0].body == kept[0].body && read[0].recorded_at_ms == kept[0].recorded_at_ms);
    assert!(phone.history_notes().unwrap() == [note]);

    phone.send_text(bob.clone(), "gone".into(), None).unwrap();
    phone.set_ephemeral_history_chats(Vec::new()).unwrap();
    phone.send_text(bob.clone(), "kept".into(), None).unwrap();
    assert_eq!(lines(&phone, &bob), ["one", "kept"]);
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
