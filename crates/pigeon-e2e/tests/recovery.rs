// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Old messages for a person who lost every device, over a real relay, with
//! the recovery key they wrote down (ADR 0018).

use std::sync::Arc;

use pigeon_client::client::{
    ClientError, fetch_history_attachment, find_history_backup, restore_history, sync_history,
};
use pigeon_client::history::{
    HistoryError, HistoryOption, RecoveryError, RecoveryKey, RecoveryPhase,
};
use pigeon_e2e::attachment::{content, fetch, file, receive, send};
use pigeon_e2e::cloud::{Cloud, shown, text};
use pigeon_e2e::scenario::{befriend, is_message, pair};
use pigeon_e2e::{Peer, World};

fn back_up(peer: &Peer, cloud: &Arc<Cloud>) {
    let store = cloud.clone();
    peer.client()
        .use_history(HistoryOption::Backup { store })
        .expect("open history");
}

fn sync(peer: &Peer) {
    while sync_history(&mut *peer.client()).expect("sync").more {}
}

/// Makes a recovery key and types back what was shown.
fn write_down(peer: &Peer) -> String {
    let mut client = peer.client();
    let shown = client.create_recovery_key().expect("make a key").to_text();
    let typed = RecoveryKey::parse(&shown).expect("read the key");
    client.confirm_recovery_key(&typed).expect("confirm it");
    shown.to_string()
}

fn texts(peer: &Peer) -> Vec<String> {
    shown(peer).iter().map(|m| text(m).to_string()).collect()
}

fn refusal(peer: &Peer, key: &RecoveryKey) -> RecoveryError {
    match restore_history(&mut *peer.client(), key) {
        Err(ClientError::History(HistoryError::Recovery(error))) => error,
        other => panic!("the key was not refused: {other:?}"),
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_person_who_lost_every_device_gets_old_messages_with_their_recovery_key() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let cloud = Arc::new(Cloud::default());
    let photo = content(300 * 1024);
    let old_key = {
        let mut phone = world.peer("Bob");
        back_up(&phone, &cloud);
        pair(&mut alice, &mut phone);
        let described = file("image/jpeg", "beach.jpg");
        let (id, _) = send(&alice, "Bob", "", &photo, &described);
        let (_, attachments) = receive(&mut phone, &id);
        let bytes = fetch(&phone, &attachments[0]).expect("fetch the photo");
        let photo_message = shown(&phone)[1].message.clone();
        phone
            .client()
            .history_mut()
            .expect("history is on")
            .keep_attachment(&photo_message, 0, &mut bytes.as_slice())
            .expect("keep the photo");
        phone.send("Alice", "from the lost phone");
        let key = write_down(&phone);
        sync(&phone);
        phone.crash();
        std::fs::remove_dir_all(phone.home()).expect("lose the phone");
        RecoveryKey::parse(&key).expect("read the paper")
    };

    let mut second = world.peer("Bob's next phone");
    back_up(&second, &cloud);
    let stranger = world.peer("Eve");
    back_up(&stranger, &Arc::default());
    let wrong = RecoveryKey::parse(&write_down(&stranger)).expect("read a key");
    assert_eq!(refusal(&second, &wrong), RecoveryError::WrongKey);
    let found = find_history_backup(&mut *second.client(), &old_key).expect("find the backup");
    assert!(found.backed_up_at_ms.is_some());
    restore_history(&mut *second.client(), &old_key).expect("restore");
    sync(&second);
    let before = ["first", "", "from the lost phone"];
    assert_eq!(texts(&second), before);
    assert!(second.client().contacts().is_empty(), "it trusts nobody");
    let photo_message = shown(&second)[1].message.clone();
    fetch_history_attachment(&mut *second.client(), &photo_message, 0).expect("fetch the photo");
    let mut opened = Vec::new();
    second
        .client()
        .history()
        .expect("history is on")
        .open_attachment(&photo_message, 0, &mut opened)
        .expect("open the photo");
    assert!(opened == photo, "the photo is intact");

    befriend(&mut alice, &mut second);
    let new_key = RecoveryKey::parse(&write_down(&second)).expect("read the new key");
    alice.send("Bob's next phone", "after the new key");
    second.expect("the message", |b| {
        is_message(b, "Alice", "after the new key")
    });
    sync(&second);
    let third = world.peer("Bob's third phone");
    back_up(&third, &cloud);
    assert!(matches!(
        refusal(&third, &old_key),
        RecoveryError::Replaced { .. }
    ));
    restore_history(&mut *third.client(), &new_key).expect("restore again");
    sync(&third);
    let mut all = before.to_vec();
    all.extend(["first", "after the new key"]);
    assert_eq!(texts(&third), all);
    let status = third.client().recovery_status().expect("the status");
    assert_eq!(status.phase, RecoveryPhase::On);
}
