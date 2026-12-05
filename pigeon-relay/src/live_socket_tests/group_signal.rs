// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Group relay protocol 10: quiet appends store without a push, and `signal`
//! reaches the group's other open protocol-10 readers and is never stored.

use std::net::SocketAddr;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use super::group::{keys, GROUP_ID};
use super::{config, start, Socket};
use crate::app::{self, AppState};
use crate::group::store::{CapabilityRegistration, GroupRegistration};
use crate::signal::MAX_SIGNALS_PER_WINDOW;
use crate::signing::SigningKey;

const PROTOCOL_10_REQUIRED: &str = "quiet and signal require group relay protocol 10";

impl Socket {
    fn group_v10(address: SocketAddr) -> Self {
        Self::connect_path(address, "/group/ws", 9, 10)
    }

    /// Sends `frame` and returns the reply, skipping the `wake` a reader
    /// gets for its own append.
    fn request(&mut self, frame: Value) -> Value {
        self.send(frame);
        loop {
            let reply = self.receive();
            if reply["type"] != "wake" {
                return reply;
            }
        }
    }
}

/// Capability 0 appends, reads, and controls; 1 and 2 only read.
fn register(state: &AppState, keys: &[SigningKey; 3]) {
    let capabilities = keys
        .iter()
        .enumerate()
        .map(|(index, key)| CapabilityRegistration {
            capability_id: [index as u8 + 1; 32],
            public_key: key.public_key(),
            can_append: index == 0,
            can_read: true,
            can_control: index == 0,
        })
        .collect();
    state
        .group
        .store
        .lock()
        .unwrap()
        .register_at(
            GroupRegistration {
                coordination_id: GROUP_ID,
                authorization_generation: 0,
                permanent_controller_public_key: keys[0].public_key(),
                capabilities,
            },
            0,
        )
        .unwrap();
}

async fn relay() -> (
    AppState,
    SocketAddr,
    tokio::task::JoinHandle<()>,
    [SigningKey; 3],
) {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    std::mem::forget(directory);
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state.clone()).await;
    (state, address, server, keys)
}

fn entries(socket: &mut Socket) -> Vec<Value> {
    let reply = socket.request(json!({"type":"fetch","after_cursor":0}));
    reply["entries"].as_array().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_negotiates_the_highest_shared_group_protocol() {
    let (_state, address, server, _keys) = relay().await;
    let mut current = Socket::upgrade(address, "/group/ws");
    let reply =
        current.request(json!({"type":"hello","min_protocol_version":9,"max_protocol_version":10}));
    assert_eq!(reply["type"], "compatible");
    assert_eq!(reply["protocol_version"], 10);

    let mut older = Socket::upgrade(address, "/group/ws");
    let reply =
        older.request(json!({"type":"hello","min_protocol_version":9,"max_protocol_version":9}));
    assert_eq!(reply["protocol_version"], 9);

    let mut newer = Socket::upgrade(address, "/group/ws");
    let reply =
        newer.request(json!({"type":"hello","min_protocol_version":11,"max_protocol_version":12}));
    assert_eq!(reply["type"], "incompatible");
    assert_eq!(reply["protocol_version"], 10);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_append_is_stored_and_wakes_readers_without_a_push() {
    let (state, address, server, keys) = relay().await;
    let mut writer = Socket::group_v10(address);
    writer.authenticate(0, &keys[0]);
    let mut reader = Socket::group_v10(address);
    reader.authenticate(1, &keys[1]);

    let reply = writer.request(json!({"type":"append","ciphertext":B64.encode([1]),"quiet":true}));
    assert_eq!(reply, json!({"type":"appended","sequence":1}));
    assert_eq!(reader.receive()["type"], "wake");
    assert_eq!(entries(&mut reader)[0]["ciphertext"], B64.encode([1]));
    assert!(state.push.notified().is_empty());

    let reply = writer.request(json!({"type":"append","ciphertext":B64.encode([2])}));
    assert_eq!(reply["type"], "appended");
    assert!(!state.push.notified().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_reaches_other_protocol_10_readers_and_is_never_stored() {
    let (state, address, server, keys) = relay().await;
    let mut sender = Socket::group_v10(address);
    sender.authenticate(0, &keys[0]);
    let mut current = Socket::group_v10(address);
    current.authenticate(1, &keys[1]);
    let mut older = Socket::connect(address);
    older.authenticate(2, &keys[2]);

    let ciphertext = B64.encode([7, 7]);
    let reply = sender.request(json!({"type":"signal","ciphertext":ciphertext}));
    assert_eq!(reply, json!({"type":"ok"}));
    assert_eq!(
        current.receive(),
        json!({"type":"signal","ciphertext":ciphertext})
    );
    older.expect_no_frame();
    sender.expect_no_frame();
    assert!(entries(&mut current).is_empty());
    assert!(state.push.notified().is_empty());
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_gets_the_same_reply_whether_or_not_anyone_listens() {
    let (_state, address, server, keys) = relay().await;
    let mut sender = Socket::group_v10(address);
    sender.authenticate(0, &keys[0]);
    let signal = json!({"type":"signal","ciphertext":B64.encode([3])});
    let unheard = sender.request(signal.clone());
    let mut reader = Socket::group_v10(address);
    reader.authenticate(1, &keys[1]);
    let heard = sender.request(signal);
    assert_eq!(reader.receive()["type"], "signal");
    assert_eq!(unheard, heard);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protocol_9_session_is_refused_quiet_and_signal_and_keeps_appending() {
    let (state, address, server, keys) = relay().await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    for frame in [
        json!({"type":"append","ciphertext":B64.encode([1]),"quiet":true}),
        json!({"type":"append","ciphertext":B64.encode([1]),"quiet":false}),
        json!({"type":"signal","ciphertext":B64.encode([1])}),
    ] {
        let reply = writer.request(frame);
        assert_eq!(reply["type"], "error");
        assert_eq!(reply["message"], PROTOCOL_10_REQUIRED);
    }
    assert!(state.push.notified().is_empty());
    let reply = writer.request(json!({"type":"append","ciphertext":B64.encode([1])}));
    assert_eq!(reply, json!({"type":"appended","sequence":1}));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_needs_an_authenticated_capability_that_may_append() {
    let (_state, address, server, keys) = relay().await;
    let signal = json!({"type":"signal","ciphertext":B64.encode([1])});
    let mut anonymous = Socket::group_v10(address);
    assert_eq!(anonymous.request(signal.clone())["type"], "error");

    let mut listener = Socket::group_v10(address);
    listener.authenticate(2, &keys[2]);
    let mut reader = Socket::group_v10(address);
    reader.authenticate(1, &keys[1]);
    assert_eq!(
        reader.request(signal)["message"],
        "group operation rejected"
    );
    listener.expect_no_frame();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_is_checked_like_an_append() {
    let (state, address, server, keys) = relay().await;
    let max = state.group.store.lock().unwrap().config().max_entry_bytes;
    let mut sender = Socket::group_v10(address);
    sender.authenticate(0, &keys[0]);
    for ciphertext in [
        String::new(),
        "not base64!".into(),
        B64.encode(vec![0; max + 1]),
    ] {
        let reply = sender.request(json!({"type":"signal","ciphertext":ciphertext}));
        assert_eq!(reply["message"], "group operation rejected");
    }
    let reply = sender.request(json!({"type":"signal","ciphertext":B64.encode(vec![0; max])}));
    assert_eq!(reply["type"], "ok");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn signals_are_rate_limited_per_connection() {
    let (_state, address, server, keys) = relay().await;
    let signal = json!({"type":"signal","ciphertext":B64.encode([1])});
    let mut sender = Socket::group_v10(address);
    sender.authenticate(0, &keys[0]);
    for _ in 0..MAX_SIGNALS_PER_WINDOW {
        assert_eq!(sender.request(signal.clone())["type"], "ok");
    }
    let refused = sender.request(signal.clone());
    assert_eq!(refused["message"], "signal rate exceeded");
    let reply = sender.request(json!({"type":"append","ciphertext":B64.encode([1]),"quiet":true}));
    assert_eq!(reply["type"], "appended");

    let mut fresh = Socket::group_v10(address);
    fresh.authenticate(0, &keys[0]);
    assert_eq!(fresh.request(signal)["type"], "ok");
    server.abort();
}
