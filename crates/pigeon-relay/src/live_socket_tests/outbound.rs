// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! What the relay does for a client that reads slowly or not at all, and for
//! the clients next to it.

use std::net::SocketAddr;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::json;

use super::group::{keys, register, GROUP_ID};
use super::mailbox::address_of;
use super::{config, start, Socket};
use crate::app::{self, AppState};
use crate::limits::MAX_GROUP_ITEM_BYTES;
use crate::signing::SigningKey;

fn relay() -> (AppState, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.group.max_total_bytes = 2 * MAX_GROUP_ITEM_BYTES;
    settings.group.max_fetch_batch_bytes = MAX_GROUP_ITEM_BYTES;
    (app::build_state(settings).unwrap(), directory)
}

fn publish(address: SocketAddr, mailbox: &str, ciphertexts: impl Iterator<Item = String>) {
    let mut publisher = Socket::connect_mailbox(address);
    for ciphertext in ciphertexts {
        publisher.send(json!({"type":"publish","recipient":mailbox,"ciphertext":ciphertext}));
        assert_eq!(publisher.receive()["type"], "published");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_client_that_stops_reading_stops_being_served() {
    let (state, _directory) = relay();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state.clone()).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    writer.send(json!({"type":"append","ciphertext":B64.encode(vec![0xa5_u8; 512 * 1024])}));
    assert_eq!(writer.receive()["type"], "appended");

    let mut other = Socket::connect(address);
    other.authenticate(2, &keys[2]);
    other.send(json!({"type":"advance","sequence":1}));
    assert_eq!(other.receive()["type"], "ok");

    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    for _ in 0..16 {
        reader.send(json!({"type":"fetch","after_cursor":0}));
    }
    reader.send(json!({"type":"advance","sequence":1}));
    tokio::time::sleep(Duration::from_secs(3)).await;
    let queued = |state: &AppState| state.group.store.lock().unwrap().entry_count(&GROUP_ID);
    assert_eq!(queued(&state), 1, "the relay kept building unread replies");

    for _ in 0..16 {
        assert_eq!(reader.receive()["type"], "entries");
    }
    assert_eq!(reader.receive()["type"], "ok");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn mail_published_while_a_long_backlog_drains_arrives_on_the_same_connection() {
    const BACKLOG: usize = 500;
    let (state, _directory) = relay();
    let (address, server) = start(state).await;
    let owner = SigningKey::from_seed(&[31; 32]);
    let mailbox = address_of(&owner);
    publish(
        address,
        &mailbox,
        (0..BACKLOG).map(|index| format!("{index:065535}")),
    );
    let mut reader = Socket::connect_mailbox(address);
    assert_eq!(reader.claim("subscribe", &mailbox, &owner)["type"], "ok");
    tokio::time::sleep(Duration::from_millis(500)).await;
    publish(address, &mailbox, std::iter::once("last".to_owned()));

    for index in 0..BACKLOG {
        assert_eq!(
            reader.receive()["ciphertext"],
            format!("{index:065535}").as_str()
        );
    }
    assert_eq!(reader.receive()["ciphertext"], "last");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_third_reader_replaces_the_oldest_and_gets_live_mail() {
    let (state, _directory) = relay();
    let (address, server) = start(state).await;
    let owner = SigningKey::from_seed(&[32; 32]);
    let mailbox = address_of(&owner);
    for kind in ["subscribe", "invite_subscribe"] {
        let mut readers: Vec<Socket> = (0..3)
            .map(|_| {
                let mut reader = Socket::connect_mailbox(address);
                assert_eq!(reader.claim(kind, &mailbox, &owner)["type"], "ok");
                reader
            })
            .collect();
        let mut publisher = Socket::connect_mailbox(address);
        let publish = if kind == "subscribe" {
            "publish"
        } else {
            "invite_publish"
        };
        publisher.send(json!({"type":publish,"recipient":mailbox,"ciphertext":"bmV3"}));
        assert_eq!(publisher.receive()["type"], "published");
        assert_eq!(readers[2].receive()["ciphertext"], "bmV3");
        assert_eq!(readers[1].receive()["ciphertext"], "bmV3");
        readers[0].expect_closed();
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_mailbox_reader_is_disconnected_and_a_pinging_one_is_not() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.mailbox_idle = Duration::from_secs(1);
    let (address, server) = start(app::build_state(settings).unwrap()).await;
    let owner = SigningKey::from_seed(&[33; 32]);
    let mailbox = address_of(&owner);
    let mut silent = Socket::connect_mailbox(address);
    assert_eq!(silent.claim("subscribe", &mailbox, &owner)["type"], "ok");
    let mut pinging = Socket::connect_mailbox(address);
    assert_eq!(pinging.claim("subscribe", &mailbox, &owner)["type"], "ok");
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        pinging.ping();
    }
    silent.expect_closed();
    publish(address, &mailbox, std::iter::once("bmV3".to_owned()));
    assert_eq!(pinging.receive()["ciphertext"], "bmV3");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_message_arrives_whole_in_small_frames() {
    let (state, _directory) = relay();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let ciphertext = B64.encode(vec![0xa5_u8; 512 * 1024]);
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    writer.send(json!({"type":"append","ciphertext":ciphertext}));
    assert_eq!(writer.receive()["type"], "appended");
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"fetch","after_cursor":0}));

    let mut message = Vec::new();
    let mut opcodes = Vec::new();
    loop {
        let (last, opcode, fragment) = reader.read_fragment();
        assert!(fragment.len() <= 64 * 1024);
        message.extend(fragment);
        opcodes.push(opcode);
        if last {
            break;
        }
    }
    assert_eq!(opcodes[0], 1);
    assert!(opcodes.len() > 1 && opcodes[1..].iter().all(|opcode| *opcode == 0));
    let page: serde_json::Value = serde_json::from_slice(&message).unwrap();
    assert_eq!(page["entries"][0]["ciphertext"], ciphertext);
    server.abort();
}
