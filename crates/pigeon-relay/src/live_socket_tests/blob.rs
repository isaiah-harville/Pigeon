// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;

use serde_json::{Value, json};

use super::group::{GROUP_ID, keys, register};
use super::{Socket, config, start};
use crate::app;
use crate::blob::blob_locator;
use crate::group::protocol::blob_put_transcript;
use crate::group::store::GroupCapability;
use crate::limits::{MAX_BLOB_BYTES, MAX_BLOB_TEXT_FRAME_BYTES};
use crate::signing::SigningKey;
use crate::signing::tests::encode_signature;

const RECIPIENT: [u8; 32] = [5; 32];

fn connect(address: SocketAddr) -> Socket {
    Socket::connect_path(address, "/blob/ws", 1, 1)
}

fn put_mailbox(socket: &mut Socket, blob: &[u8]) -> Value {
    socket.send(
        json!({"type":"put_mailbox","locator":hex::encode(blob_locator(blob)),
        "recipient":hex::encode(RECIPIENT),"size":blob.len()}),
    );
    socket.try_send_binary(blob).unwrap();
    socket.receive()
}

fn put_group(socket: &mut Socket, index: usize, key: &SigningKey, blob: &[u8]) -> Value {
    let capability = GroupCapability {
        coordination_id: GROUP_ID,
        capability_id: [index as u8 + 1; 32],
        public_key: key.public_key(),
    };
    let locator = blob_locator(blob);
    let signature = key.sign(&blob_put_transcript(&capability, &locator, 2));
    socket.send(json!({"type":"put_group","locator":hex::encode(locator),
        "coordination_id":hex::encode(GROUP_ID),"capability_id":hex::encode(capability.capability_id),
        "readers":2,"signature":encode_signature(&signature),"size":blob.len()}));
    socket.try_send_binary(blob).unwrap();
    socket.receive()
}

fn get(socket: &mut Socket, blob: &[u8]) -> Value {
    socket.send(json!({"type":"get","locator":hex::encode(blob_locator(blob))}));
    socket.receive()
}

fn stored(blob: &[u8]) -> Value {
    json!({"type":"stored","locator":hex::encode(blob_locator(blob))})
}

fn refused(blob: &[u8], reason: &str) -> Value {
    json!({"type":"error","locator":hex::encode(blob_locator(blob)),"reason":reason})
}

fn protocol_error() -> Value {
    json!({"type":"error","reason":"protocol"})
}

#[tokio::test(flavor = "multi_thread")]
async fn mailbox_blob_is_fetched_three_times_by_each_of_fifteen_devices_then_missing() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut sender = connect(address);
    let blob = vec![0xa5; MAX_BLOB_BYTES];
    assert_eq!(put_mailbox(&mut sender, &blob), stored(&blob));
    assert_eq!(put_mailbox(&mut sender, &blob), stored(&blob));

    let mut reader = connect(address);
    for _ in 0..45 {
        assert_eq!(
            get(&mut reader, &blob),
            json!({"type":"blob","locator":hex::encode(blob_locator(&blob)),"size":MAX_BLOB_BYTES})
        );
        assert_eq!(reader.receive_binary(), blob);
    }
    assert_eq!(
        get(&mut reader, &blob),
        json!({"type":"missing","locator":hex::encode(blob_locator(&blob))})
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn blob_that_misstates_its_size_or_locator_is_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut sender = connect(address);
    sender.send(
        json!({"type":"put_mailbox","locator":hex::encode(blob_locator(b"chunk")),
        "recipient":hex::encode(RECIPIENT),"size":6}),
    );
    sender.try_send_binary(b"chunk").unwrap();
    assert_eq!(sender.receive(), refused(b"chunk", "rejected"));
    sender.send(
        json!({"type":"put_mailbox","locator":hex::encode(blob_locator(b"chunk")),
        "recipient":hex::encode(RECIPIENT),"size":5}),
    );
    sender.try_send_binary(b"chunK").unwrap();
    assert_eq!(sender.receive(), refused(b"chunk", "rejected"));
    assert_eq!(
        get(&mut sender, b"chunk"),
        json!({"type":"missing","locator":hex::encode(blob_locator(b"chunk"))})
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn group_put_needs_a_current_appending_capability_signature() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut socket = connect(address);

    assert_eq!(
        put_group(&mut socket, 1, &keys[1], b"reader chunk"),
        refused(b"reader chunk", "unauthorized")
    );
    assert_eq!(
        put_group(&mut socket, 0, &keys[1], b"forged chunk"),
        refused(b"forged chunk", "unauthorized")
    );
    assert_eq!(
        put_group(&mut socket, 0, &keys[0], b"member chunk"),
        stored(b"member chunk")
    );
    for _ in 0..6 {
        assert_eq!(get(&mut socket, b"member chunk")["type"], "blob");
        assert_eq!(socket.receive_binary(), b"member chunk");
    }
    assert_eq!(get(&mut socket, b"member chunk")["type"], "missing");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn binary_frame_without_a_put_header_is_a_protocol_error() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut socket = connect(address);
    socket.try_send_binary(b"stray").unwrap();
    assert_eq!(socket.receive(), protocol_error());
    assert_eq!(put_mailbox(&mut socket, b"chunk"), stored(b"chunk"));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn text_frame_where_a_blob_belongs_fails_that_put_and_is_answered_itself() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut socket = connect(address);
    socket.send(
        json!({"type":"put_mailbox","locator":hex::encode(blob_locator(b"chunk")),
        "recipient":hex::encode(RECIPIENT),"size":5}),
    );
    assert_eq!(get(&mut socket, b"chunk"), refused(b"chunk", "protocol"));
    assert_eq!(
        socket.receive(),
        json!({"type":"missing","locator":hex::encode(blob_locator(b"chunk"))})
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_before_hello_are_protocol_errors_and_other_versions_are_incompatible() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut socket = Socket::upgrade(address, "/blob/ws");
    assert_eq!(get(&mut socket, b"chunk"), protocol_error());
    socket.send(json!({"type":"hello","min_protocol_version":2,"max_protocol_version":3}));
    let reply = socket.receive();
    assert_eq!(reply["type"], "incompatible");
    assert_eq!(reply["min_protocol_version"], 1);
    socket.send(json!({"type":"hello","min_protocol_version":1,"max_protocol_version":2}));
    let reply = socket.receive();
    assert_eq!(reply["type"], "compatible");
    assert_eq!(reply["protocol_version"], 1);
    assert_eq!(reply["relay_version"], env!("CARGO_PKG_VERSION"));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_text_frame_closes_the_connection() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut socket = connect(address);
    let _ = socket.try_send_text(&" ".repeat(MAX_BLOB_TEXT_FRAME_BYTES + 1));
    socket.expect_closed();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_blob_frame_closes_the_connection() {
    let directory = tempfile::tempdir().unwrap();
    let (address, server) = start(app::build_state(config(&directory)).unwrap()).await;
    let mut socket = connect(address);
    let blob = vec![1; MAX_BLOB_BYTES + 1];
    socket.send(
        json!({"type":"put_mailbox","locator":hex::encode(blob_locator(&blob)),
        "recipient":hex::encode(RECIPIENT),"size":blob.len()}),
    );
    let _ = socket.try_send_binary(&blob);
    socket.expect_closed();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn full_mailbox_scope_answers_at_capacity() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.blob.max_blobs_per_scope = 1;
    let (address, server) = start(app::build_state(settings).unwrap()).await;
    let mut socket = connect(address);
    assert_eq!(put_mailbox(&mut socket, b"first"), stored(b"first"));
    assert_eq!(
        put_mailbox(&mut socket, b"second"),
        refused(b"second", "at_capacity")
    );
    server.abort();
}
