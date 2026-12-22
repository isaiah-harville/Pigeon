// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use sha2::{Digest, Sha256};

use super::protocol::{
    gate_protocol_message, select_protocol, ClientMsg, ProtocolGate, ServerMsg,
    PROTOCOL_MAX_VERSION, PROTOCOL_MIN_VERSION,
};
use crate::mailbox::store::{parse_address, Config, ADDRESS_BYTES, MAX_CIPHERTEXT_LEN};
use crate::mailbox::{
    challenge_transcript, mailbox_address, register_push, unregister_push, verify_ownership,
    Publication, Service, PUSH_UNREGISTERED,
};
use crate::push::PushRegistry;
use crate::signing::tests::encode_signature;
use crate::signing::SigningKey;
use crate::socket::outbound::tests::{socket, TestSocket};
use crate::source::tests::source;
use crate::source::Source;

mod corpus;
mod delivery;
mod durability;
mod protocol;
mod subscriptions;

struct TestState {
    _directory: Option<tempfile::TempDir>,
    mailbox: Service,
    source: Source,
    push: Arc<PushRegistry>,
}

fn state(ttl_secs: u64, max_queue: usize) -> TestState {
    bounded_state(ttl_secs, max_queue, usize::MAX, usize::MAX)
}

fn bounded_state(
    ttl_secs: u64,
    max_queue: usize,
    max_mailboxes: usize,
    max_total_bytes: usize,
) -> TestState {
    let directory = tempfile::tempdir().unwrap();
    let mailbox = Service::durable(
        Config {
            ttl_secs,
            max_queue,
            max_mailbox_bytes: usize::MAX,
            max_mailboxes,
            max_total_bytes,
        },
        crate::durable::MailboxJournal::open(directory.path()).unwrap(),
        0,
    )
    .unwrap();
    TestState {
        _directory: Some(directory),
        mailbox,
        source: source(),
        push: Arc::new(PushRegistry::new(None, Duration::from_secs(30))),
    }
}

fn publish(state: &TestState, recipient: String, ciphertext: String) -> ServerMsg {
    publish_as(state, recipient, ciphertext, None)
}

fn publish_as(
    state: &TestState,
    recipient: String,
    ciphertext: String,
    request_id: Option<String>,
) -> ServerMsg {
    state.mailbox.publish(
        &state.source,
        &state.push,
        Publication {
            recipient,
            ciphertext,
            request_id,
            delivery: None,
        },
    )
}

fn refused(reply: &ServerMsg) -> bool {
    matches!(reply, ServerMsg::Error { message, .. } if message == "relay at capacity")
}

/// Subscribes a new connection to `mailbox` and starts its delivery.
fn read_mailbox(state: &TestState, mailbox: &str, conn_id: u64) -> TestSocket {
    let (outbox, client) = socket();
    let service = state.mailbox.clone();
    let new_mail = service.subscribe(mailbox, conn_id, outbox.clone(), false);
    let mailbox = mailbox.to_owned();
    tokio::spawn(async move { service.deliver(&mailbox, outbox, new_mail).await });
    client
}

/// Everything the relay has sent the client once it has nothing more to do.
async fn received(client: &mut TestSocket) -> Vec<String> {
    let mut ciphertexts = Vec::new();
    while let Ok(Some(frame)) =
        tokio::time::timeout(Duration::from_millis(100), client.next()).await
    {
        ciphertexts.push(frame["ciphertext"].as_str().unwrap().to_owned());
    }
    ciphertexts
}

fn addr(byte: u8) -> String {
    hex::encode([byte; ADDRESS_BYTES])
}

fn queue_len(state: &TestState, mailbox: &str) -> usize {
    state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(mailbox)
        .map_or(0, |m| m.queue.len())
}

fn total_bytes(state: &TestState) -> usize {
    state.mailbox.store.lock().unwrap().total_bytes()
}

fn mailbox_count(state: &TestState) -> usize {
    state.mailbox.store.lock().unwrap().len()
}

fn subscriber_count(state: &TestState, mailbox: &str) -> usize {
    state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(mailbox)
        .map_or(0, |m| m.subscribers.len())
}

fn state_first_id(state: &TestState, mailbox: &str) -> String {
    state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(mailbox)
        .unwrap()
        .queue[0]
        .id
        .clone()
}

fn durable_state(dir: &std::path::Path, max_queue: usize, now: u64) -> TestState {
    let mailbox = Service::durable(
        Config {
            ttl_secs: 3600,
            max_queue,
            max_mailbox_bytes: usize::MAX,
            max_mailboxes: 100,
            max_total_bytes: usize::MAX,
        },
        crate::durable::MailboxJournal::open(dir).unwrap(),
        now,
    )
    .unwrap();
    TestState {
        _directory: None,
        mailbox,
        source: source(),
        push: Arc::new(PushRegistry::new(None, Duration::from_secs(30))),
    }
}
