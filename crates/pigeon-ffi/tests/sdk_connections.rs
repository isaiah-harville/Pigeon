// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Relay states, cancelled transfers, and moving a client, as a host sees
//! them without a relay.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pigeon_ffi::sdk::{
    AttachmentMetadata, AttachmentTransfer, MessagingClient, MessagingConfig, MessagingError,
    RelayState, erase_messaging_storage, messaging_identity_exists, probe_relay,
};
use tempfile::TempDir;

/// Loopback with nothing listening: refused at once.
const RELAY: &str = "ws://127.0.0.1:1/ws";

fn config(dir: &Path) -> MessagingConfig {
    MessagingConfig {
        storage_dir: dir.to_string_lossy().into_owned(),
        passphrase: "a passphrase".into(),
        relay_ca_file: None,
    }
}

fn create(home: &TempDir, name: &str) -> Arc<MessagingClient> {
    let config = config(&home.path().join(name));
    MessagingClient::create(config, name.into(), vec![RELAY.into()]).unwrap()
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn a_relay_is_stopped_then_offline_with_a_reason() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let state = || ada.relay_states().unwrap().remove(0);
    assert_eq!(state().state, RelayState::Stopped);
    assert_eq!((state().url.as_str(), state().dropped), (RELAY, false));
    assert!(ada.group_relay_states().is_empty());

    ada.start().unwrap();
    let started = std::time::Instant::now();
    while !matches!(state().state, RelayState::Offline { .. }) {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    ada.reconnect().unwrap();
    assert!(ada.is_started());
    ada.stop();
    assert_eq!(state().state, RelayState::Stopped);
}

#[test]
fn a_probe_of_nothing_fails_as_a_relay_error() {
    let refused = block_on(probe_relay(RELAY.into(), None));
    assert!(matches!(refused, Err(MessagingError::Relay { .. })));
    let invalid = block_on(probe_relay("https://relay.example".into(), None));
    assert!(matches!(invalid, Err(MessagingError::Invalid { .. })));
}

#[test]
fn unregistering_push_reports_the_relays_it_could_not_reach() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    ada.set_push_token(Some("a1b2".into())).unwrap();
    ada.start().unwrap();
    assert_eq!(block_on(ada.unregister_push(200)).unwrap(), [RELAY]);
}

#[test]
fn a_cancelled_transfer_fails_as_cancelled() {
    let home = tempfile::tempdir().unwrap();
    let (ada, bob) = (create(&home, "Ada"), create(&home, "Bob"));
    ada.add_contact(bob.card_qr_payload().unwrap(), true)
        .unwrap();
    let file = home.path().join("notes.txt");
    std::fs::write(&file, b"notes").unwrap();
    let transfer = AttachmentTransfer::new();
    transfer.cancel();
    let cancelled = block_on(ada.upload_attachment(
        bob.member_id(),
        file.to_string_lossy().into_owned(),
        metadata(),
        Some(transfer.clone()),
    ));
    assert!(matches!(cancelled, Err(MessagingError::Cancelled)));
    assert_eq!(block_on(transfer.next_progress()), None);

    let failed = AttachmentTransfer::new();
    let missing = block_on(ada.upload_attachment(
        "not a contact".into(),
        file.to_string_lossy().into_owned(),
        metadata(),
        Some(failed.clone()),
    ));
    assert!(matches!(missing, Err(MessagingError::Unknown { .. })));
    assert_eq!(
        block_on(failed.next_progress()),
        None,
        "nobody waits forever"
    );
}

fn metadata() -> AttachmentMetadata {
    AttachmentMetadata {
        media_type: "text/plain".into(),
        file_name: None,
        width: 0,
        height: 0,
        duration_ms: 0,
        thumbnail: None,
    }
}

#[test]
fn an_exported_client_is_frozen_until_it_is_cancelled_or_erased() {
    let home = tempfile::tempdir().unwrap();
    let ada = create(&home, "Ada");
    let state = ada.export_state().unwrap();
    assert!(ada.is_exported().unwrap());
    for refused in [ada.start(), ada.set_name("Eve".into())] {
        assert!(matches!(refused, Err(MessagingError::Exported)));
    }

    let copy = config(&home.path().join("copy"));
    let moved = MessagingClient::import_state(copy, state.clone()).unwrap();
    assert_eq!(moved.member_id(), ada.member_id());
    assert!(!moved.is_exported().unwrap());
    drop(moved);

    ada.cancel_export().unwrap();
    ada.set_name("Ada L".into()).unwrap();
    assert_eq!(ada.name(), "Ada L");
    ada.export_state().unwrap();
    ada.close();
    let dir = home.path().join("Ada").to_string_lossy().into_owned();
    erase_messaging_storage(dir.clone()).unwrap();
    assert!(!messaging_identity_exists(dir));
}
