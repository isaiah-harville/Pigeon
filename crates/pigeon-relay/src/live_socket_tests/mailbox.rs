// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use super::{config, start, Socket};
use crate::app;
use crate::limits::MAX_MAILBOX_FRAME_BYTES;
use crate::mailbox::protocol::{PROTOCOL_MAX_VERSION, PROTOCOL_MIN_VERSION};
use crate::mailbox::{challenge_transcript, mailbox_address};
use crate::signing::tests::encode_signature;
use crate::signing::SigningKey;

impl Socket {
    pub(super) fn connect_mailbox(address: SocketAddr) -> Self {
        Self::connect_path(address, "/ws", PROTOCOL_MIN_VERSION, PROTOCOL_MAX_VERSION)
    }

    /// Subscribes to `mailbox` and answers the challenge as `key`.
    pub(super) fn claim(&mut self, kind: &str, mailbox: &str, key: &SigningKey) -> Value {
        self.send(json!({"type":kind,"mailbox":mailbox}));
        let challenge = self.receive();
        assert_eq!(challenge["type"], "challenge");
        let nonce: [u8; 32] = B64
            .decode(challenge["nonce"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        self.send(json!({
            "type":"auth",
            "public_key":hex::encode(key.public_key().as_bytes()),
            "signature":encode_signature(&key.sign(&challenge_transcript(&nonce))),
        }));
        self.receive()
    }
}

pub(super) fn address_of(key: &SigningKey) -> String {
    hex::encode(mailbox_address(&key.public_key()))
}

#[tokio::test(flavor = "multi_thread")]
async fn mailbox_publish_survives_subscribe_and_is_removed_only_after_ack() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;
    let key = SigningKey::from_seed(&[9; 32]);
    let mailbox = address_of(&key);
    let ciphertext = B64.encode([1, 1, 3, 4, 5]);
    let mut publisher = Socket::connect_mailbox(address);
    publisher.send(json!({"type":"publish","recipient":mailbox,"ciphertext":ciphertext,"request_id":"relay-integration"}));
    let published = publisher.receive();
    assert_eq!(published["type"], "published");
    assert_eq!(published["request_id"], "relay-integration");

    let mut subscriber = Socket::connect_mailbox(address);
    assert_eq!(subscriber.claim("subscribe", &mailbox, &key)["type"], "ok");
    let delivered = subscriber.receive();
    assert_eq!(delivered["type"], "envelope");
    assert_eq!(delivered["id"], published["id"]);
    assert_eq!(delivered["ciphertext"], ciphertext);

    subscriber.send(json!({"type":"ack","id":delivered["id"]}));
    drop(subscriber);
    let mut reopened = Socket::connect_mailbox(address);
    assert_eq!(reopened.claim("subscribe", &mailbox, &key)["type"], "ok");
    reopened.expect_no_frame();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn mailbox_and_invite_refuse_a_key_that_does_not_hash_to_the_address() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;
    let owner = SigningKey::from_seed(&[9; 32]);
    let intruder = SigningKey::from_seed(&[10; 32]);
    let mut publisher = Socket::connect_mailbox(address);
    publisher.send(
        json!({"type":"publish","recipient":address_of(&owner),"ciphertext":B64.encode([1])}),
    );
    assert_eq!(publisher.receive()["type"], "published");

    for kind in ["subscribe", "invite_subscribe"] {
        let mut socket = Socket::connect_mailbox(address);
        let refused = socket.claim(kind, &address_of(&owner), &intruder);
        assert_eq!(refused["type"], "error");
        assert_eq!(refused["message"], "authentication failed");
        let unhashed = hex::encode(&owner.public_key().as_bytes()[..32]);
        assert_eq!(
            socket.claim(kind, &unhashed, &owner)["message"],
            "authentication failed"
        );
        socket.expect_no_frame();
    }

    let mut invite = Socket::connect_mailbox(address);
    assert_eq!(
        invite.claim("invite_subscribe", &address_of(&owner), &owner)["type"],
        "ok"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn mailbox_frame_over_its_limit_closes_the_socket_before_and_after_auth() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;
    let key = SigningKey::from_seed(&[9; 32]);
    let oversized = json!({"type":"publish","recipient":address_of(&key),
        "ciphertext":"A".repeat(MAX_MAILBOX_FRAME_BYTES + 8 * 1024)})
    .to_string();

    let mut anonymous = Socket::connect_mailbox(address);
    let _ = anonymous.try_send_text(&oversized);
    anonymous.expect_closed();

    let mut owner = Socket::connect_mailbox(address);
    assert_eq!(
        owner.claim("subscribe", &address_of(&key), &key)["type"],
        "ok"
    );
    let _ = owner.try_send_text(&oversized);
    owner.expect_closed();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn ed25519_era_mailbox_client_is_refused_at_negotiation() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;
    let mut socket = Socket::upgrade(address, "/ws");
    socket.send(json!({"type":"hello","min_protocol_version":2,"max_protocol_version":3}));
    let reply = socket.receive();
    assert_eq!(reply["type"], "incompatible");
    assert_eq!(reply["min_protocol_version"], PROTOCOL_MIN_VERSION);
    server.abort();
}
