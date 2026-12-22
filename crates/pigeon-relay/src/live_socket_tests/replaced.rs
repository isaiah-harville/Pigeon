// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A member whose session was down while its capability was replaced
//! authenticates with the replaced capability, reads the commit in the
//! coordinator log, and can do nothing else with it.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Value};

use super::group::{keys, register, GROUP_ID};
use super::{config, start, Socket};
use crate::app;
use crate::group::protocol::challenge_transcript;
use crate::group::store::GroupCapability;
use crate::signing::tests::encode_signature;
use crate::signing::SigningKey;

impl Socket {
    /// Answers the challenge for `capability_id` with `key`. Returns the
    /// relay's last reply: the challenge's refusal, or the answer to `auth`.
    fn authenticate_as(&mut self, capability_id: [u8; 32], key: &SigningKey) -> Value {
        self.send(
            json!({"type":"authenticate","coordination_id":hex::encode(GROUP_ID),
            "capability_id":hex::encode(capability_id)}),
        );
        let challenge = self.receive();
        if challenge["type"] != "challenge" {
            return challenge;
        }
        let nonce: [u8; 32] = B64
            .decode(challenge["nonce"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let capability = GroupCapability {
            coordination_id: GROUP_ID,
            capability_id,
            public_key: key.public_key(),
        };
        self.send(json!({"type":"auth","signature":encode_signature(&key.sign(&challenge_transcript(&capability, &nonce)))}));
        self.receive()
    }

    fn reply_to(&mut self, request: Value) -> Value {
        self.send(request);
        self.receive()
    }
}

/// Every member's capability with a fresh id, as an MLS commit's
/// replacement makes them.
fn replacement(keys: &[SigningKey; 3], generation: u64) -> Value {
    let capabilities: Vec<Value> = keys
        .iter()
        .enumerate()
        .map(|(index, key)| {
            json!({"capability_id":hex::encode([generation as u8 * 16 + index as u8; 32]),
                "public_key":hex::encode(key.public_key().as_bytes()),
                "can_append":true,"can_read":true,"can_control":index == 0})
        })
        .collect();
    json!({"type":"replace_capabilities","expected_generation":generation - 1,
        "new_generation":generation,
        "permanent_controller_public_key":hex::encode(keys[0].public_key().as_bytes()),
        "capabilities":capabilities})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_capability_reads_the_coordinator_log_and_nothing_else() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);
    let receipt = admin.reply_to(json!({"type":"coordinator_submit","claimed_base_epoch":1,
        "candidate":B64.encode(b"commit")}));
    assert_eq!(receipt["type"], "coordinator_receipt");
    assert_eq!(admin.reply_to(replacement(&keys, 1))["type"], "ok");

    let mut returning = Socket::connect(address);
    assert_eq!(
        returning.authenticate_as([3; 32], &keys[2])["type"],
        "replaced"
    );
    let candidates = returning.reply_to(json!({"type":"coordinator_fetch","after_sequence":0}));
    assert_eq!(candidates["type"], "coordinator_candidates");
    assert_eq!(
        candidates["candidates"][0]["candidate"],
        B64.encode(b"commit")
    );
    for refused in [
        json!({"type":"fetch","after_cursor":0}),
        json!({"type":"advance","sequence":1}),
        json!({"type":"append","ciphertext":B64.encode([5])}),
        json!({"type":"coordinator_submit","claimed_base_epoch":2,"candidate":B64.encode(b"forged")}),
        json!({"type":"deposit_welcome","locator":hex::encode([7; 32]),"welcome":B64.encode([1]),"readers":1}),
        replacement(&keys, 2),
        json!({"type":"revoke_group","expected_generation":1}),
    ] {
        let kind = refused["type"].clone();
        assert_eq!(returning.reply_to(refused)["type"], "error", "{kind}");
    }

    let mut current = Socket::connect(address);
    assert_eq!(current.authenticate_as([18; 32], &keys[2])["type"], "ok");
    current.send(json!({"type":"fetch","after_cursor":0}));
    assert_eq!(current.receive()["type"], "entries");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_capability_cannot_be_answered_with_another_members_key() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut admin = Socket::connect(address);
    admin.authenticate(0, &keys[0]);
    assert_eq!(admin.reply_to(replacement(&keys, 1))["type"], "ok");

    let mut impostor = Socket::connect(address);
    assert_eq!(impostor.authenticate_as([3; 32], &keys[1])["type"], "error");
    server.abort();
}
