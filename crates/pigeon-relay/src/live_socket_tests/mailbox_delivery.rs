// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Mailbox protocol 6: quiet publishes store without a push, live publishes
//! reach open protocol-6 subscribers and store nothing.

use std::net::SocketAddr;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use super::mailbox::address_of;
use super::{config, start, Socket};
use crate::app::{self, AppState};
use crate::mailbox::store::MAX_CIPHERTEXT_LEN;
use crate::signal::MAX_SIGNALS_PER_WINDOW;
use crate::signing::SigningKey;

impl Socket {
    fn connect_mailbox_v5(address: SocketAddr) -> Self {
        Self::connect_path(address, "/ws", 5, 5)
    }

    fn connect_mailbox_v6(address: SocketAddr) -> Self {
        Self::connect_path(address, "/ws", 5, 6)
    }

    fn publish(&mut self, mailbox: &str, ciphertext: &str, delivery: Option<&str>) -> Value {
        let mut frame = json!({"type":"publish","recipient":mailbox,"ciphertext":ciphertext,"request_id":"item-1"});
        if let Some(delivery) = delivery {
            frame["delivery"] = json!(delivery);
        }
        self.send(frame);
        self.receive()
    }
}

async fn relay() -> (AppState, SocketAddr, tokio::task::JoinHandle<()>) {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state.clone()).await;
    std::mem::forget(directory);
    (state, address, server)
}

fn owner() -> (SigningKey, String) {
    let key = SigningKey::from_seed(&[21; 32]);
    let mailbox = address_of(&key);
    (key, mailbox)
}

fn stored(state: &AppState, mailbox: &str) -> usize {
    state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(mailbox)
        .map_or(0, |entry| entry.queue.len())
}

fn without_id(mut reply: Value) -> Value {
    reply.as_object_mut().unwrap().remove("id");
    reply
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_negotiates_the_highest_shared_mailbox_protocol() {
    let (_state, address, server) = relay().await;
    let mut current = Socket::upgrade(address, "/ws");
    current.send(json!({"type":"hello","min_protocol_version":5,"max_protocol_version":6}));
    let reply = current.receive();
    assert_eq!(reply["protocol_version"], 6);
    assert_eq!(reply["min_protocol_version"], 5);
    assert_eq!(reply["max_protocol_version"], 6);

    let mut older = Socket::upgrade(address, "/ws");
    older.send(json!({"type":"hello","min_protocol_version":5,"max_protocol_version":5}));
    assert_eq!(older.receive()["protocol_version"], 5);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_publish_is_stored_and_delivered_without_a_push() {
    let (state, address, server) = relay().await;
    let (key, mailbox) = owner();
    let mut subscriber = Socket::connect_mailbox_v6(address);
    assert_eq!(subscriber.claim("subscribe", &mailbox, &key)["type"], "ok");
    let mut publisher = Socket::connect_mailbox_v6(address);

    let reply = publisher.publish(&mailbox, "cXVpZXQ=", Some("quiet"));
    assert_eq!(reply["type"], "published");
    assert_eq!(reply["request_id"], "item-1");
    let envelope = subscriber.receive();
    assert_eq!(envelope["type"], "envelope");
    assert_eq!(envelope["ciphertext"], "cXVpZXQ=");
    assert_eq!(stored(&state, &mailbox), 1);
    assert!(state.push.notified().is_empty());

    assert_eq!(
        publisher.publish(&mailbox, "bG91ZA==", None)["type"],
        "published"
    );
    assert_eq!(state.push.notified(), vec![mailbox.clone()]);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_publish_reaches_only_open_protocol_6_subscribers_and_stores_nothing() {
    let (state, address, server) = relay().await;
    let (key, mailbox) = owner();
    let mut current = Socket::connect_mailbox_v6(address);
    assert_eq!(current.claim("subscribe", &mailbox, &key)["type"], "ok");
    let mut older = Socket::connect_mailbox_v5(address);
    assert_eq!(older.claim("subscribe", &mailbox, &key)["type"], "ok");
    let mut publisher = Socket::connect_mailbox_v6(address);

    let reply = publisher.publish(&mailbox, "dHlwaW5n", Some("live"));
    assert_eq!(reply["type"], "published");
    assert_eq!(reply["request_id"], "item-1");
    assert_eq!(
        current.receive(),
        json!({"type":"signal","ciphertext":"dHlwaW5n"})
    );
    older.expect_no_frame();
    assert_eq!(stored(&state, &mailbox), 0);
    assert!(state.push.notified().is_empty());

    drop(current);
    let mut reopened = Socket::connect_mailbox_v6(address);
    assert_eq!(reopened.claim("subscribe", &mailbox, &key)["type"], "ok");
    reopened.expect_no_frame();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_publish_gets_the_same_reply_whether_or_not_anyone_listens() {
    let (state, address, server) = relay().await;
    let (key, mailbox) = owner();
    let mut publisher = Socket::connect_mailbox_v6(address);
    let unheard = publisher.publish(&mailbox, "dHlwaW5n", Some("live"));

    let mut subscriber = Socket::connect_mailbox_v6(address);
    assert_eq!(subscriber.claim("subscribe", &mailbox, &key)["type"], "ok");
    let heard = publisher.publish(&mailbox, "dHlwaW5n", Some("live"));
    assert_eq!(subscriber.receive()["type"], "signal");

    assert_eq!(without_id(unheard), without_id(heard));
    assert_eq!(
        state
            .mailbox
            .store
            .lock()
            .unwrap()
            .get(&mailbox)
            .map(|m| m.queue.len()),
        Some(0)
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_protocol_5_session_is_refused_a_delivery_and_keeps_publishing() {
    let (state, address, server) = relay().await;
    let (_, mailbox) = owner();
    let mut publisher = Socket::connect_mailbox_v5(address);
    for delivery in ["quiet", "live"] {
        let reply = publisher.publish(&mailbox, "AQID", Some(delivery));
        assert_eq!(reply["type"], "error");
        assert_eq!(reply["message"], "delivery requires mailbox protocol 6");
        assert_eq!(reply["request_id"], "item-1");
    }
    assert_eq!(stored(&state, &mailbox), 0);
    assert_eq!(
        publisher.publish(&mailbox, "AQID", None)["type"],
        "published"
    );
    assert_eq!(stored(&state, &mailbox), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_publish_is_checked_like_a_stored_one() {
    let (state, address, server) = relay().await;
    let (_, mailbox) = owner();
    let mut publisher = Socket::connect_mailbox_v6(address);
    assert_eq!(
        publisher.publish(&mailbox, "", Some("live"))["message"],
        "invalid ciphertext"
    );
    assert_eq!(
        publisher.publish(&mailbox, &"A".repeat(MAX_CIPHERTEXT_LEN + 1), Some("live"))["message"],
        "invalid ciphertext"
    );
    assert_eq!(
        publisher.publish("not-a-mailbox", "AQID", Some("live"))["message"],
        "invalid recipient"
    );
    publisher
        .send(json!({"type":"publish","recipient":mailbox,"ciphertext":"AQID","delivery":"loud"}));
    assert_eq!(publisher.receive()["message"], "malformed message");
    assert_eq!(stored(&state, &mailbox), 0);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn live_publishes_are_rate_limited_per_connection() {
    let (_state, address, server) = relay().await;
    let (_, mailbox) = owner();
    let ciphertext = B64.encode([7]);
    let mut publisher = Socket::connect_mailbox_v6(address);
    for _ in 0..MAX_SIGNALS_PER_WINDOW {
        assert_eq!(
            publisher.publish(&mailbox, &ciphertext, Some("live"))["type"],
            "published"
        );
    }
    let refused = publisher.publish(&mailbox, &ciphertext, Some("live"));
    assert_eq!(refused["type"], "error");
    assert_eq!(refused["message"], "live publish rate exceeded");
    assert_eq!(refused["request_id"], "item-1");
    assert_eq!(
        publisher.publish(&mailbox, &ciphertext, Some("quiet"))["type"],
        "published"
    );

    let mut fresh = Socket::connect_mailbox_v6(address);
    assert_eq!(
        fresh.publish(&mailbox, &ciphertext, Some("live"))["type"],
        "published"
    );
    server.abort();
}
