// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The drainer and the hub's push registration against a scripted relay on a
//! loopback socket.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use pigeon_core::SigningKeypair;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

use super::{drain_to_spool, DrainReport, Hub, PushToken, Updates};
use crate::client::Client;
use crate::spool::Spool;
use crate::tls::{self, TlsRoots};
use crate::vault::{Vault, TEST_COST};
use crate::wake::WakeSettings;

const SEED: [u8; 32] = [5; 32];
const TOKEN: &str = "a1b2c3d4";

/// A relay that speaks the mailbox handshake to one connection, then sends
/// `frames` and records what the client sends. For each ack it also records
/// whether the spool held that envelope when the ack arrived.
struct ScriptedRelay {
    url: String,
    received: Arc<Mutex<Vec<Value>>>,
    acks: Arc<Mutex<Vec<(String, bool)>>>,
}

#[derive(Clone)]
enum Script {
    Envelope(&'static str, Vec<u8>),
    Signal(Vec<u8>),
}

impl ScriptedRelay {
    async fn start(frames: Vec<Script>, spool: Option<PathBuf>, answers: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let acks = Arc::new(Mutex::new(Vec::new()));
        let (log, acked) = (received.clone(), acks.clone());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let reply = |frame: Value| Message::Text(frame.to_string());
            let replies = [
                json!({"type": "compatible", "protocol_version": 6}),
                json!({"type": "challenge", "nonce": B64.encode([9u8; 32])}),
                json!({"type": "ok"}),
            ];
            for answer in replies {
                let Some(Ok(Message::Text(text))) = socket.next().await else {
                    return;
                };
                log.lock()
                    .unwrap()
                    .push(serde_json::from_str(&text).unwrap());
                if !answers {
                    std::future::pending::<()>().await;
                }
                socket.send(reply(answer)).await.unwrap();
            }
            let mut by_id = Vec::new();
            for frame in &frames {
                let sent = match frame {
                    Script::Envelope(id, bytes) => {
                        by_id.push((id.to_string(), bytes.clone()));
                        json!({"type": "envelope", "id": id, "ciphertext": B64.encode(bytes), "ts": 1})
                    }
                    Script::Signal(bytes) => {
                        json!({"type": "signal", "ciphertext": B64.encode(bytes)})
                    }
                };
                socket.send(reply(sent)).await.unwrap();
            }
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "ack" {
                    let id = frame["id"].as_str().unwrap().to_owned();
                    let bytes = &by_id.iter().find(|(known, _)| *known == id).unwrap().1;
                    let held = spool.as_deref().is_some_and(|dir| holds(dir, bytes));
                    acked.lock().unwrap().push((id, held));
                }
                log.lock().unwrap().push(frame);
            }
        });
        Self {
            url,
            received,
            acks,
        }
    }

    fn types(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .map(|frame| frame["type"].as_str().unwrap().to_owned())
            .collect()
    }

    fn acks(&self) -> Vec<(String, bool)> {
        self.acks.lock().unwrap().clone()
    }
}

fn holds(dir: &Path, envelope: &[u8]) -> bool {
    let suffix = format!("-{}.envelope", hex::encode(Sha256::digest(envelope)));
    std::fs::read_dir(dir).is_ok_and(|listing| {
        listing
            .flatten()
            .any(|item| item.file_name().to_string_lossy().ends_with(&suffix))
    })
}

async fn drain(relay: &ScriptedRelay, token: Option<&PushToken>, spool: &Spool) -> DrainReport {
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let settings = settings(&[&relay.url], token);
    drain_to_spool(&SEED, &settings, spool, tls, deadline).await
}

fn settings(relays: &[&String], token: Option<&PushToken>) -> WakeSettings {
    WakeSettings {
        relays: relays.iter().map(|url| url.to_string()).collect(),
        draining: vec![],
        push_token: token.cloned(),
        relay_ca_file: None,
    }
}

#[tokio::test]
async fn the_drainer_acks_an_envelope_only_after_the_spool_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let frames = vec![
        Script::Envelope("1", b"first".to_vec()),
        Script::Envelope("2", b"second".to_vec()),
    ];
    let relay = ScriptedRelay::start(frames, Some(dir.path().into()), true).await;
    let spool = Spool::new(dir.path().into());

    let report = drain(&relay, None, &spool).await;

    assert_eq!(
        report,
        DrainReport {
            spooled: 2,
            unreachable: vec![]
        }
    );
    assert_eq!(relay.acks(), [("1".into(), true), ("2".into(), true)]);
    let spooled: Vec<_> = spool
        .entries()
        .unwrap()
        .into_iter()
        .map(|e| e.envelope)
        .collect();
    assert_eq!(spooled, [b"first".to_vec(), b"second".to_vec()]);
    let subscribe = &relay.received.lock().unwrap()[1];
    let key = SigningKeypair::from_seed(&SEED);
    assert_eq!(
        subscribe["mailbox"],
        hex::encode(pigeon_core::mailbox_address(&key.public_key()))
    );
}

#[tokio::test]
async fn a_full_spool_leaves_the_rest_unacked() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..Spool::MAX_ENTRIES - 1 {
        let name = format!("{index:015}-{index:064x}.envelope");
        std::fs::write(dir.path().join(name), b"x").unwrap();
    }
    let frames = vec![
        Script::Envelope("1", b"fits".to_vec()),
        Script::Envelope("2", b"refused".to_vec()),
        Script::Envelope("3", b"never tried".to_vec()),
    ];
    let relay = ScriptedRelay::start(frames, Some(dir.path().into()), true).await;

    let report = drain(&relay, None, &Spool::new(dir.path().into())).await;
    // The drainer hangs up at the refusal; let the relay read the ack first.
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(report.spooled, 1);
    assert_eq!(relay.acks(), [("1".into(), true)]);
}

#[tokio::test]
async fn a_signal_is_neither_spooled_nor_acked() {
    let dir = tempfile::tempdir().unwrap();
    let frames = vec![
        Script::Signal(b"typing".to_vec()),
        Script::Envelope("1", b"stored".to_vec()),
    ];
    let relay = ScriptedRelay::start(frames, Some(dir.path().into()), true).await;
    let spool = Spool::new(dir.path().into());

    let report = drain(&relay, None, &spool).await;

    assert_eq!(report.spooled, 1);
    assert_eq!(relay.acks(), [("1".into(), true)]);
    assert_eq!(spool.entries().unwrap().len(), 1);
    assert!(!holds(dir.path(), b"typing"));
}

#[tokio::test]
async fn the_drainer_registers_the_push_token_after_the_relay_authenticates_it() {
    let dir = tempfile::tempdir().unwrap();
    let with = ScriptedRelay::start(vec![], None, true).await;
    let without = ScriptedRelay::start(vec![], None, true).await;
    let spool = Spool::new(dir.path().into());
    let token = PushToken::parse(TOKEN).unwrap();

    drain(&with, Some(&token), &spool).await;
    drain(&without, None, &spool).await;

    assert_eq!(
        with.types(),
        ["hello", "subscribe", "auth", "register_push"]
    );
    assert_eq!(with.received.lock().unwrap()[3]["token"], TOKEN);
    assert_eq!(without.types(), ["hello", "subscribe", "auth"]);
}

#[tokio::test]
async fn a_relay_that_never_authenticates_is_reported_and_the_others_still_drain() {
    let dir = tempfile::tempdir().unwrap();
    let silent = ScriptedRelay::start(vec![], None, false).await;
    let answering =
        ScriptedRelay::start(vec![Script::Envelope("1", b"m".to_vec())], None, true).await;
    let spool = Spool::new(dir.path().into());
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(3);
    let settings = settings(&[&silent.url, &answering.url], None);

    let report = drain_to_spool(&SEED, &settings, &spool, tls, deadline).await;

    assert_eq!(report.spooled, 1);
    assert_eq!(report.unreachable, vec![silent.url.clone()]);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn the_drainer_also_reads_a_dropped_relay_and_gives_it_no_push_token() {
    let dir = tempfile::tempdir().unwrap();
    let late = vec![Script::Envelope("1", b"sent to the old relay".to_vec())];
    let dropped = ScriptedRelay::start(late, Some(dir.path().into()), true).await;
    let advertised = ScriptedRelay::start(vec![], None, true).await;
    let vault_dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(vault_dir.path(), "pw", TEST_COST).unwrap();
    let mut client = Client::create(Arc::new(vault), "Bob", vec![dropped.url.clone()]).unwrap();
    client.set_relays(vec![advertised.url.clone()]).unwrap();
    let token = PushToken::parse(TOKEN).unwrap();
    client.set_push_token(Some(token)).unwrap();
    let settings = WakeSettings::of(&client, None);
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let spool = Spool::new(dir.path().into());

    let report = drain_to_spool(&SEED, &settings, &spool, tls, deadline).await;

    assert_eq!(report.spooled, 1);
    assert_eq!(dropped.types(), ["hello", "subscribe", "auth", "ack"]);
    assert_eq!(
        advertised.types(),
        ["hello", "subscribe", "auth", "register_push"]
    );
}

#[tokio::test]
async fn the_hub_registers_the_push_token_on_advertised_relays_only() {
    let advertised = ScriptedRelay::start(vec![], None, true).await;
    let dropped = ScriptedRelay::start(vec![], None, true).await;
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
    let mut client = Client::create(Arc::new(vault), "Bob", vec![dropped.url.clone()]).unwrap();
    client.set_relays(vec![advertised.url.clone()]).unwrap();
    assert!(client.is_draining(&dropped.url));
    let tls = tls::client_config(&TlsRoots::WebPki).unwrap();
    client
        .set_push_token(Some(PushToken::parse(TOKEN).unwrap()))
        .unwrap();
    let hub = Hub::new(Arc::new(Mutex::new(client)), Updates::default(), tls);

    hub.start(true);
    let started = Instant::now();
    while advertised.types().len() < 4 && started.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(
        advertised.types(),
        ["hello", "subscribe", "auth", "register_push"]
    );
    assert_eq!(dropped.types(), ["hello", "subscribe", "auth"]);
}
