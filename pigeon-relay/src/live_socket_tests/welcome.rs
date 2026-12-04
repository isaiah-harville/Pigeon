// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use super::group::{keys, register};
use super::{config, start, Socket};
use crate::app;

const REJECTED: &str = "group operation rejected";

fn locator(byte: u8) -> String {
    hex::encode([byte; 32])
}

fn deposit(socket: &mut Socket, locator: &str, welcome: &[u8], readers: u32) -> Value {
    socket.send(json!({"type":"deposit_welcome","locator":locator,"welcome":B64.encode(welcome),"readers":readers}));
    socket.receive()
}

fn fetch(socket: &mut Socket, locator: &str) -> Value {
    socket.send(json!({"type":"fetch_welcome","locator":locator}));
    socket.receive()
}

fn connect_version(address: SocketAddr, min: u32, max: u32) -> (Socket, Value) {
    let mut socket = Socket::upgrade(address, "/group/ws");
    socket.send(json!({"type":"hello","min_protocol_version":min,"max_protocol_version":max}));
    let reply = socket.receive();
    (socket, reply)
}

#[tokio::test(flavor = "multi_thread")]
async fn member_deposits_a_welcome_and_an_unauthenticated_joiner_fetches_it() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);

    let deposited = deposit(&mut admin, &locator(7), b"opaque welcome", 1);
    assert_eq!(
        deposited,
        json!({"type":"welcome_deposited","locator":locator(7)})
    );
    assert_eq!(
        deposit(&mut admin, &locator(7), b"opaque welcome", 1),
        deposited
    );
    assert_eq!(
        deposit(&mut admin, &locator(7), b"other welcome", 1)["message"],
        REJECTED
    );

    let mut joiner = Socket::connect(address);
    assert_eq!(
        fetch(&mut joiner, &locator(7)),
        json!({"type":"welcome_drop","locator":locator(7),"welcome":B64.encode(b"opaque welcome")})
    );
    assert_eq!(
        fetch(&mut joiner, &locator(8)),
        json!({"type":"welcome_missing","locator":locator(8)})
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn deposit_needs_an_authenticated_appending_capability_on_protocol_9() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;

    let mut anonymous = Socket::connect(address);
    assert_eq!(
        deposit(&mut anonymous, &locator(1), b"welcome", 1)["message"],
        REJECTED
    );

    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    assert_eq!(
        deposit(&mut reader, &locator(2), b"welcome", 1)["message"],
        REJECTED
    );

    let (mut old_admin, hello) = connect_version(address, 8, 8);
    assert_eq!(hello["protocol_version"], 8);
    old_admin.authenticate(0, &keys[0]);
    assert_eq!(
        deposit(&mut old_admin, &locator(3), b"welcome", 1)["message"],
        REJECTED
    );
    assert_eq!(fetch(&mut old_admin, &locator(3))["message"], REJECTED);

    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);
    for (welcome, readers) in [(&b""[..], 1), (&b"welcome"[..], 0), (&b"welcome"[..], 129)] {
        assert_eq!(
            deposit(&mut admin, &locator(4), welcome, readers)["message"],
            REJECTED
        );
    }
    admin.send(json!({"type":"deposit_welcome","locator":"00","welcome":B64.encode(b"welcome"),"readers":1}));
    assert_eq!(admin.receive()["message"], REJECTED);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_still_negotiates_8_for_current_apps_and_9_for_welcome_drop_clients() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;
    for (min, max, expected) in [(8, 8, 8), (8, 9, 9), (9, 9, 9)] {
        let (_, reply) = connect_version(address, min, max);
        assert_eq!(reply["type"], "compatible");
        assert_eq!(reply["protocol_version"], expected);
    }
    let (_, reply) = connect_version(address, 10, 10);
    assert_eq!(reply["type"], "incompatible");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_gets_four_fetches_and_drops_end_after_three_per_reader() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);
    assert_eq!(
        deposit(&mut admin, &locator(7), b"welcome", 1)["type"],
        "welcome_deposited"
    );

    let mut joiner = Socket::connect(address);
    for _ in 0..3 {
        assert_eq!(fetch(&mut joiner, &locator(7))["type"], "welcome_drop");
    }
    assert_eq!(fetch(&mut joiner, &locator(7))["type"], "welcome_missing");
    assert_eq!(fetch(&mut joiner, &locator(7))["message"], REJECTED);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn full_group_drop_budget_answers_capacity_and_keeps_existing_drops() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.welcome.max_per_group = 1;
    let state = app::build_state(settings).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);
    assert_eq!(
        deposit(&mut admin, &locator(1), b"first", 1)["type"],
        "welcome_deposited"
    );
    assert_eq!(
        deposit(&mut admin, &locator(2), b"second", 1)["message"],
        "capacity"
    );
    let mut joiner = Socket::connect(address);
    assert_eq!(
        fetch(&mut joiner, &locator(1))["welcome"],
        B64.encode(b"first")
    );
    server.abort();
}
