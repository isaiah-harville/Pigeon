// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::json;

use super::{Socket, config, start};
use crate::app::{self, AppState};
use crate::group::protocol::{
    GROUP_PROTOCOL_MIN_VERSION, challenge_transcript, registration_transcript,
    verify_admission_solution,
};
use crate::group::store::{CapabilityRegistration, GroupRegistration};
use crate::limits::{MAX_GROUP_ITEM_BYTES, MAX_GROUP_PRE_AUTH_FRAME_BYTES};
use crate::signing::SigningKey;
use crate::signing::tests::encode_signature;

pub(super) const GROUP_ID: [u8; 32] = [42; 32];

impl Socket {
    pub(super) fn connect(address: SocketAddr) -> Self {
        Self::connect_path(
            address,
            "/group/ws",
            GROUP_PROTOCOL_MIN_VERSION,
            GROUP_PROTOCOL_MIN_VERSION,
        )
    }

    pub(super) fn authenticate(&mut self, index: usize, key: &SigningKey) {
        let capability_id = [index as u8 + 1; 32];
        self.send(json!({"type":"authenticate","coordination_id":hex::encode(GROUP_ID),"capability_id":hex::encode(capability_id)}));
        let challenge = self.receive();
        assert_eq!(challenge["type"], "challenge");
        let nonce: [u8; 32] = B64
            .decode(challenge["nonce"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        let capability = crate::group::store::GroupCapability {
            coordination_id: GROUP_ID,
            capability_id,
            public_key: key.public_key(),
        };
        self.send(json!({"type":"auth","signature":encode_signature(&key.sign(&challenge_transcript(&capability, &nonce)))}));
        assert_eq!(self.receive()["type"], "ok");
    }
}

pub(super) fn keys() -> [SigningKey; 3] {
    [
        SigningKey::from_seed(&[1; 32]),
        SigningKey::from_seed(&[2; 32]),
        SigningKey::from_seed(&[3; 32]),
    ]
}

fn capability(index: usize, key: &SigningKey) -> CapabilityRegistration {
    CapabilityRegistration {
        capability_id: [index as u8 + 1; 32],
        public_key: key.public_key(),
        can_append: index == 0,
        can_read: index != 0,
        can_control: index == 0,
    }
}

pub(super) fn register(state: &AppState, keys: &[SigningKey; 3]) {
    let capabilities = keys
        .iter()
        .enumerate()
        .map(|(index, key)| capability(index, key))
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

#[tokio::test(flavor = "multi_thread")]
async fn new_registration_requires_bound_work_and_reused_solution_fails() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.group_admission_difficulty = 8;
    let state = app::build_state(settings).unwrap();
    let keys = keys();
    let capabilities = keys
        .iter()
        .enumerate()
        .map(|(index, key)| capability(index, key))
        .collect::<Vec<_>>();
    let transcript = registration_transcript(GROUP_ID, 0, keys[0].public_key(), &capabilities);
    let wires = capabilities.iter().map(|entry| json!({
        "capability_id": hex::encode(entry.capability_id), "public_key": hex::encode(entry.public_key.as_bytes()),
        "can_append": entry.can_append, "can_read": entry.can_read, "can_control": entry.can_control,
    })).collect::<Vec<_>>();
    let registration = json!({"type":"register", "coordination_id":hex::encode(GROUP_ID),
        "authorization_generation":0, "permanent_controller_public_key":hex::encode(keys[0].public_key().as_bytes()),
        "capabilities":wires, "signature":encode_signature(&keys[0].sign(&transcript))});
    let (address, server) = start(state.clone()).await;
    let mut socket = Socket::connect(address);
    socket.send(registration.clone());
    let challenge = socket.receive();
    assert_eq!(challenge["type"], "registration_challenge");
    let nonce: [u8; 32] = B64
        .decode(challenge["nonce"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let solution = (0_u64..)
        .find(|value| verify_admission_solution(&nonce, &transcript, &value.to_be_bytes(), 8))
        .unwrap()
        .to_be_bytes();
    let mut wrong = registration.clone();
    wrong["admission_solution"] = json!(B64.encode([0_u8; 7]));
    socket.send(wrong);
    assert_eq!(socket.receive()["type"], "error");
    let mut solved = registration;
    solved["admission_solution"] = json!(B64.encode(solution));
    socket.send(solved.clone());
    assert_eq!(socket.receive()["type"], "registered");
    assert!(state.group.store.lock().unwrap().contains_group(&GROUP_ID));
    let mut another = solved;
    another["coordination_id"] = json!(hex::encode([99_u8; 32]));
    let another_transcript =
        registration_transcript([99_u8; 32], 0, keys[0].public_key(), &capabilities);
    another["signature"] = json!(encode_signature(&keys[0].sign(&another_transcript)));
    socket.send(another);
    assert_eq!(socket.receive()["type"], "error");
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn backlog_over_512_is_fetchable_across_live_socket_pages() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let group = state
        .group
        .store
        .lock()
        .unwrap()
        .resolve_capability(GROUP_ID, [1; 32], 0)
        .unwrap();
    for sequence in 1..=513_u16 {
        state
            .group
            .store
            .lock()
            .unwrap()
            .append(&group, sequence.to_be_bytes().to_vec(), crate::clock::now())
            .unwrap();
    }
    let (address, server) = start(state).await;
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"fetch","after_cursor":0}));
    let first = reader.receive();
    let entries = first["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 512);
    assert_eq!(entries[0]["sequence"], 1);
    assert_eq!(entries[511]["sequence"], 512);
    reader.send(json!({"type":"fetch","after_cursor":512}));
    let second = reader.receive();
    assert_eq!(second["entries"].as_array().unwrap().len(), 1);
    assert_eq!(second["entries"][0]["sequence"], 513);
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_client_frame_does_not_hide_following_valid_fetch() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let group = state
        .group
        .store
        .lock()
        .unwrap()
        .resolve_capability(GROUP_ID, [1; 32], 0)
        .unwrap();
    state
        .group
        .store
        .lock()
        .unwrap()
        .append(&group, vec![7], crate::clock::now())
        .unwrap();
    let (address, server) = start(state).await;
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send_text("{bad json");
    assert_eq!(reader.receive()["type"], "error");
    reader.send(json!({"type":"fetch","after_cursor":0}));
    let response = reader.receive();
    assert_eq!(response["entries"][0]["ciphertext"], B64.encode([7]));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn opaque_malformed_core_entry_does_not_hide_following_entry() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    writer.send(json!({"type":"append","ciphertext":B64.encode([0xff])}));
    assert_eq!(writer.receive()["sequence"], 1);
    writer.send(json!({"type":"append","ciphertext":B64.encode([0x01, 0x02])}));
    assert_eq!(writer.receive()["sequence"], 2);

    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"fetch","after_cursor":0}));
    let entries = reader.receive()["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["sequence"], 1);
    assert_eq!(entries[0]["ciphertext"], B64.encode([0xff]));
    assert_eq!(entries[1]["sequence"], 2);
    assert_eq!(entries[1]["ciphertext"], B64.encode([0x01, 0x02]));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn coordinator_receipt_is_fetchable_after_reconnect_and_restart() {
    let directory = tempfile::tempdir().unwrap();
    let relay_config = config(&directory);
    let state = app::build_state(relay_config.clone()).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    writer.send(
        json!({"type":"coordinator_submit","claimed_base_epoch":0,"candidate":B64.encode([9])}),
    );
    let receipt = writer.receive();
    assert_eq!(receipt["type"], "coordinator_receipt");
    assert_eq!(receipt["receipt"]["sequence"], 1);
    drop(writer);
    server.abort();

    let restored = app::build_state(relay_config).unwrap();
    let (address, server) = start(restored).await;
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"coordinator_fetch","after_sequence":0}));
    let fetched = reader.receive();
    assert_eq!(fetched["type"], "coordinator_candidates");
    assert_eq!(fetched["candidates"][0]["receipt"], receipt["receipt"]);
    reader.send(json!({"type":"coordinator_fetch","after_sequence":1}));
    assert!(
        reader.receive()["candidates"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_live_reader_is_not_woken_by_later_append() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    let mut removed = Socket::connect(address);
    removed.authenticate(1, &keys[1]);
    let mut retained = Socket::connect(address);
    retained.authenticate(2, &keys[2]);
    let mut controller = capability(0, &keys[0]);
    controller.can_read = true;
    let mut retained_capability = capability(2, &keys[2]);
    retained_capability.can_append = true;
    let newcomer = SigningKey::from_seed(&[4; 32]);
    let added_capability = CapabilityRegistration {
        capability_id: [4; 32],
        public_key: newcomer.public_key(),
        can_append: true,
        can_read: true,
        can_control: false,
    };
    let encode = |capability: CapabilityRegistration| {
        json!({
            "capability_id":hex::encode(capability.capability_id),
            "public_key":hex::encode(capability.public_key.as_bytes()),
            "can_append":capability.can_append,
            "can_read":capability.can_read,
            "can_control":capability.can_control
        })
    };
    writer.send(json!({"type":"replace_capabilities","expected_generation":0,"new_generation":1,"permanent_controller_public_key":hex::encode(keys[0].public_key().as_bytes()),"capabilities":[encode(controller),encode(retained_capability),encode(added_capability)]}));
    assert_eq!(writer.receive()["type"], "ok");
    writer.send(json!({"type":"append","ciphertext":B64.encode([5])}));
    assert_eq!(writer.receive()["type"], "appended");
    assert_eq!(retained.receive()["type"], "wake");
    removed.expect_no_frame();
    removed.send(json!({"type":"fetch","after_cursor":0}));
    assert_eq!(removed.receive()["type"], "error");
    server.abort();
}

fn capability_wire(id: u8, key_hex: String, can_control: bool) -> serde_json::Value {
    json!({"capability_id":hex::encode([id; 32]),"public_key":key_hex,
        "can_append":can_control,"can_read":!can_control,"can_control":can_control})
}

#[tokio::test(flavor = "multi_thread")]
async fn ed25519_sized_registration_is_rejected_before_admission_work() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    let (address, server) = start(state.clone()).await;
    let mut socket = Socket::connect(address);
    let controller = hex::encode(keys[0].public_key().as_bytes());
    let classical_reader = capability_wire(2, hex::encode([2_u8; 32]), false);
    socket.send(
        json!({"type":"register","coordination_id":hex::encode(GROUP_ID),
        "authorization_generation":0,"permanent_controller_public_key":controller,
        "capabilities":[capability_wire(1, controller.clone(), true), classical_reader],
        "signature":encode_signature(&keys[0].sign(b"unused"))}),
    );
    assert_eq!(socket.receive()["message"], "group operation rejected");

    let classical = hex::encode([1_u8; 32]);
    socket.send(
        json!({"type":"register","coordination_id":hex::encode(GROUP_ID),
        "authorization_generation":0,"permanent_controller_public_key":classical,
        "capabilities":[capability_wire(1, classical.clone(), true)],
        "signature":B64.encode([0_u8; 64])}),
    );
    assert_eq!(socket.receive()["message"], "group operation rejected");
    assert!(!state.group.store.lock().unwrap().contains_group(&GROUP_ID));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn coordinator_receipt_verifies_in_pigeon_core_under_the_advertised_key() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    writer.send(json!({"type":"coordinator_key"}));
    let advertised = hex::decode(writer.receive()["public_key"].as_str().unwrap()).unwrap();
    let key = pigeon_core::SigningPublicKey::from_bytes(&advertised).unwrap();
    writer.send(json!({"type":"coordinator_submit","claimed_base_epoch":3,"candidate":B64.encode(b"commit")}));
    let receipt = writer.receive()["receipt"].clone();
    let fixed = |field: &str| -> [u8; 32] {
        hex::decode(receipt[field].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    };
    let signature = B64.decode(receipt["signature"].as_str().unwrap()).unwrap();
    let core = pigeon_core::CoordinatorReceipt {
        coordination_id: fixed("coordination_id"),
        sequence: receipt["sequence"].as_u64().unwrap(),
        prior_receipt_hash: fixed("prior_receipt_hash"),
        claimed_base_epoch: receipt["claimed_base_epoch"].as_u64().unwrap(),
        entry_hash: fixed("entry_hash"),
        signature: pigeon_core::Signature::from_bytes(&signature).unwrap(),
    };
    let mut chain = pigeon_core::CoordinatorChain::new(GROUP_ID, key);
    assert_eq!(chain.accept(&core, b"commit"), Ok(true));
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn frame_over_the_pre_auth_limit_closes_an_unauthenticated_group_socket() {
    let directory = tempfile::tempdir().unwrap();
    let state = app::build_state(config(&directory)).unwrap();
    let (address, server) = start(state).await;

    let mut registering = Socket::connect(address);
    registering.send_text(&" ".repeat(MAX_GROUP_PRE_AUTH_FRAME_BYTES - 16));
    assert_eq!(registering.receive()["message"], "malformed message");

    let mut unauthenticated = Socket::connect(address);
    let oversized =
        json!({"type":"append","ciphertext":"A".repeat(MAX_GROUP_PRE_AUTH_FRAME_BYTES + 8 * 1024)});
    let _ = unauthenticated.try_send_text(&oversized.to_string());
    unauthenticated.expect_closed();
    server.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn largest_group_item_round_trips_through_one_socket_frame() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.group.max_total_bytes = 2 * MAX_GROUP_ITEM_BYTES;
    settings.group.max_fetch_batch_bytes = MAX_GROUP_ITEM_BYTES;
    let state = app::build_state(settings).unwrap();
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;
    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    let ciphertext = B64.encode(vec![0xa5_u8; MAX_GROUP_ITEM_BYTES]);
    writer.send(json!({"type":"append","ciphertext":ciphertext}));
    assert_eq!(writer.receive()["type"], "appended");
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"fetch","after_cursor":0}));
    assert_eq!(reader.receive()["entries"][0]["ciphertext"], ciphertext);
    server.abort();
}
