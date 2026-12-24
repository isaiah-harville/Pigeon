// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A recovery key across the SDK seam.

use std::sync::Arc;

use pigeon_ffi::sdk::history::RecoveryPhase;
use pigeon_ffi::sdk::{MessagingClient, MessagingError};

mod history_world;
use history_world::*;

/// A device that shares no keys, as on a platform without a synced key store.
fn alone(world: &World, name: &str) -> Arc<MessagingClient> {
    let client = world.device(name, &Arc::default());
    client.use_backed_up_history(world.cloud.clone()).unwrap();
    client
}

#[tokio::test]
async fn a_key_the_user_wrote_down_brings_everything_back() {
    let world = World::new();
    let phone = alone(&world, "phone");
    let bob = world.bob(&phone);
    phone.send_text(bob.clone(), "old".into(), None).unwrap();
    let shown = phone.create_recovery_key().unwrap();
    assert!(phone.recovery_status().unwrap().awaits_confirmation);
    phone.confirm_recovery_key(shown.to_lowercase()).unwrap();
    phone.sync_history().await.unwrap();
    let status = phone.recovery_status().unwrap();
    assert_eq!(status.phase, RecoveryPhase::On);
    assert!(!status.needs_sync);
    phone.close();

    let next = alone(&world, "next");
    let found = next.find_history_backup(shown.clone()).await.unwrap();
    assert_eq!(found.backed_up_at_ms, status.backed_up_at_ms);
    next.restore_history(shown).await.unwrap();
    while next.sync_history().await.unwrap().more {}
    assert_eq!(lines(&next, &bob), ["old"]);
    assert!(next.contacts().unwrap().is_empty(), "it trusts nobody");
}

#[tokio::test]
async fn each_thing_that_is_wrong_with_a_key_has_its_own_error() {
    let world = World::new();
    let phone = alone(&world, "phone");
    let shown = phone.create_recovery_key().unwrap();
    let none = phone.find_history_backup(shown.clone()).await;
    assert!(matches!(none, Err(MessagingError::Unknown { .. })));
    let other = alone(&world, "other").create_recovery_key().unwrap();
    let wrong = phone.confirm_recovery_key(other.clone());
    assert!(matches!(wrong, Err(MessagingError::Invalid { .. })));
    let mistyped = phone.confirm_recovery_key("ABCD".into());
    assert!(matches!(mistyped, Err(MessagingError::Invalid { .. })));

    let bob = world.bob(&phone);
    phone.send_text(bob, "old".into(), None).unwrap();
    phone.confirm_recovery_key(shown.clone()).unwrap();
    phone.sync_history().await.unwrap();
    let next = alone(&world, "next");
    let wrong = next.restore_history(other).await;
    assert!(matches!(
        wrong,
        Err(MessagingError::WrongRecoveryKey { .. })
    ));
    phone.turn_off_recovery().unwrap();
    phone.sync_history().await.unwrap();
    let off = next.restore_history(shown).await;
    assert!(matches!(off, Err(MessagingError::WrongRecoveryKey { .. })));
}

#[tokio::test]
async fn shared_keys_and_a_recovery_key_work_on_one_store() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    phone.send_text(bob.clone(), "old".into(), None).unwrap();
    let shown = phone.create_recovery_key().unwrap();
    phone.confirm_recovery_key(shown.clone()).unwrap();
    phone.sync_history().await.unwrap();
    let tablet = world.device("tablet", &world.keys);
    tablet.sync_history().await.unwrap();
    assert_eq!(
        tablet.recovery_status().unwrap().phase,
        RecoveryPhase::On,
        "the key store tells the user's other devices"
    );
    let next = world.device("next", &Arc::default());
    next.restore_history(shown).await.unwrap();
    while next.sync_history().await.unwrap().more {}
    assert_eq!(lines(&next, &bob), ["old"]);
}

#[tokio::test]
async fn the_recovery_key_is_in_no_file_and_in_no_store() {
    let world = World::new();
    let phone = world.phone();
    let bob = world.bob(&phone);
    phone.send_text(bob, "old".into(), None).unwrap();
    let shown = phone.create_recovery_key().unwrap();
    phone.confirm_recovery_key(shown.clone()).unwrap();
    phone.sync_history().await.unwrap();
    let written = [shown.clone(), shown.replace(' ', "")];
    let is_in = |bytes: &[u8]| {
        written.iter().any(|text| {
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        })
    };
    let kept = world.keys.0.lock().unwrap();
    assert!(!kept.values().any(|value| is_in(value)));
    let copies = world.cloud.copies.lock().unwrap();
    assert!(!copies.values().any(|value| is_in(value)));
    for file in std::fs::read_dir(world.home.path().join("phone")).unwrap() {
        let path = file.unwrap().path();
        if path.is_file() {
            assert!(!is_in(&std::fs::read(&path).unwrap()), "{path:?}");
        }
    }
}
