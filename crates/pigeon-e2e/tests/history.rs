// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! History the client keeps, fed by a real relay, and read back by the
//! person's next phone from sealed entries alone (ADR 0018).

use std::sync::Arc;

use pigeon_client::client::{fetch_history_attachment, sync_history};
use pigeon_client::history::{HistoryOption, HistoryOrigin};
use pigeon_e2e::attachment::{content, fetch, file, receive, send};
use pigeon_e2e::cloud::{Cloud, shown, text};
use pigeon_e2e::scenario::{is_message, pair, wait_until_delivered};
use pigeon_e2e::{Peer, World};

fn keep_history(peer: &Peer, cloud: &Arc<Cloud>) {
    peer.client()
        .use_history(HistoryOption::Store {
            keys: cloud.clone(),
            store: cloud.clone(),
        })
        .expect("open history");
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_new_phone_gets_old_messages_and_photos_from_sealed_entries_alone() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut phone = world.peer("Bob");
    let cloud = Arc::new(Cloud::default());
    keep_history(&phone, &cloud);
    pair(&mut alice, &mut phone);

    let kept = alice.send("Bob", "kept across a crash");
    phone.record_without_ack("Alice's message", |b| {
        is_message(b, "Alice", "kept across a crash")
    });
    phone.crash();
    phone.reopen();
    keep_history(&phone, &cloud);
    phone.go_online();
    wait_until_delivered(&mut alice, &kept);

    let photo = content(300 * 1024);
    let described = file("image/jpeg", "beach.jpg");
    let (photo_id, _) = send(&alice, "Bob", "", &photo, &described);
    let (_, attachments) = receive(&mut phone, &photo_id);
    let bytes = fetch(&phone, &attachments[0]).expect("fetch the photo");
    let deleted = alice.send("Bob", "deleted for everyone");
    phone.expect("the next message", |b| {
        is_message(b, "Alice", "deleted for everyone")
    });
    let to_bob = alice.contact("Bob");
    alice
        .client()
        .delete_for_everyone(&to_bob, &deleted)
        .expect("delete for everyone");
    alice.kick();
    phone.expect("the deletion", |b| {
        matches!(b, pigeon_client::event::EventBody::MessageDeleted { .. })
    });
    phone.send("Alice", "from the old phone");
    let on_old = shown(&phone);
    {
        let mut client = phone.client();
        let history = client.history_mut().expect("history is on");
        history
            .keep_attachment(&on_old[2].message, 0, &mut bytes.as_slice())
            .expect("keep the photo");
        sync_history(&mut *client).expect("sync the old phone");
    }

    let new_phone = world.peer("New phone");
    keep_history(&new_phone, &cloud);
    sync_history(&mut *new_phone.client()).expect("sync the new one");

    let messages = shown(&new_phone);
    let texts: Vec<_> = messages.iter().map(text).collect();
    let expected = [
        "first",
        "kept across a crash",
        "",
        "(deleted)",
        "from the old phone",
    ];
    assert_eq!(texts, expected);
    assert!(messages.iter().all(|m| m.origin == HistoryOrigin::Store));
    let mine: Vec<_> = messages.iter().map(|message| message.mine).collect();
    assert_eq!(mine, [false, false, false, false, true]);
    fetch_history_attachment(&mut *new_phone.client(), &messages[2].message, 0)
        .expect("fetch the kept photo");
    let mut opened = Vec::new();
    new_phone
        .client()
        .history()
        .expect("history is on")
        .open_attachment(&messages[2].message, 0, &mut opened)
        .expect("open the kept photo");
    assert!(opened == photo, "the photo is intact");
}
