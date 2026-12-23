// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A mailbox relay on a loopback socket that keeps a relay's promises: a
//! subscriber gets everything not acked yet, once per subscription.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use rustls::ServerConfig;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)]
struct State {
    waiting: Vec<(String, String)>,
    connections: usize,
    open: usize,
    subscriptions: usize,
    published: Vec<String>,
    push_tokens: Vec<String>,
    ignores_unregister: bool,
    holds_receipts: bool,
    /// The protocols of a relay that speaks none of this client's.
    incompatible: Option<(u32, u32)>,
}

#[derive(Clone)]
pub(super) struct TestRelay {
    pub(super) url: String,
    state: Arc<Mutex<State>>,
    hang_ups: watch::Sender<()>,
}

impl TestRelay {
    pub(super) async fn start() -> Self {
        Self::listen(TcpListener::bind("127.0.0.1:0").await.unwrap())
    }

    pub(super) async fn start_incompatible(min: u32, max: u32) -> Self {
        let relay = Self::start().await;
        relay.state.lock().unwrap().incompatible = Some((min, max));
        relay
    }

    /// Never answers when asked to forget a push token.
    pub(super) fn ignore_unregister(&self) {
        self.state.lock().unwrap().ignores_unregister = true;
    }

    /// Takes every publish without confirming it.
    pub(super) fn hold_receipts(&self) {
        self.state.lock().unwrap().holds_receipts = true;
    }

    pub(super) fn push_tokens(&self) -> Vec<String> {
        self.state.lock().unwrap().push_tokens.clone()
    }

    pub(super) fn listen(listener: TcpListener) -> Self {
        let relay = Self {
            url: format!("ws://{}/ws", listener.local_addr().unwrap()),
            state: Arc::default(),
            hang_ups: watch::Sender::new(()),
        };
        let (state, hang_ups) = (relay.state.clone(), relay.hang_ups.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (state, mut hung_up) = (state.clone(), hang_ups.subscribe());
                tokio::spawn(async move {
                    {
                        let mut state = state.lock().unwrap();
                        state.connections += 1;
                        state.open += 1;
                    }
                    tokio::select! {
                        () = serve(stream, state.clone()) => {}
                        _ = hung_up.changed() => {}
                    }
                    state.lock().unwrap().open -= 1;
                });
            }
        });
        relay
    }

    /// Serves `wss://localhost`, so a certificate can match or miss the name.
    pub(super) async fn start_tls(tls: ServerConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay = Self {
            url: format!(
                "wss://localhost:{}/ws",
                listener.local_addr().unwrap().port()
            ),
            state: Arc::default(),
            hang_ups: watch::Sender::new(()),
        };
        let state = relay.state.clone();
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, state) = (acceptor.clone(), state.clone());
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(stream).await {
                        serve(stream, state).await;
                    }
                });
            }
        });
        relay
    }

    /// Stores an envelope the next subscription gets.
    pub(super) fn store(&self, id: &str, frame: &str) {
        self.state
            .lock()
            .unwrap()
            .waiting
            .push((id.into(), frame.into()));
    }

    /// Ids of the envelopes nobody acked.
    pub(super) fn waiting(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state.waiting.iter().map(|(id, _)| id.clone()).collect()
    }

    /// Drops every open connection, and keeps accepting new ones.
    pub(super) fn hang_up(&self) {
        self.hang_ups.send_replace(());
    }

    /// Connections accepted so far.
    pub(super) fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    /// Connections open now.
    pub(super) fn open(&self) -> usize {
        self.state.lock().unwrap().open
    }

    pub(super) fn subscriptions(&self) -> usize {
        self.state.lock().unwrap().subscriptions
    }

    /// Request ids of every publish, in order.
    pub(super) fn published(&self) -> Vec<String> {
        self.state.lock().unwrap().published.clone()
    }
}

async fn serve(stream: impl AsyncRead + AsyncWrite + Unpin, state: Arc<Mutex<State>>) {
    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        let replies = match frame["type"].as_str().unwrap() {
            "hello" => match state.lock().unwrap().incompatible {
                Some((min, max)) => vec![json!({
                    "type": "incompatible",
                    "min_protocol_version": min,
                    "max_protocol_version": max,
                })],
                None => vec![json!({"type": "compatible", "protocol_version": 6})],
            },
            "register_push" => {
                let token = frame["token"].as_str().unwrap().to_owned();
                state.lock().unwrap().push_tokens.push(token);
                vec![json!({"type": "ok", "detail": "push registered"})]
            }
            "unregister_push" => {
                let mut state = state.lock().unwrap();
                if state.ignores_unregister {
                    continue;
                }
                state.push_tokens.retain(|token| frame["token"] != **token);
                vec![json!({"type": "ok", "detail": "push unregistered"})]
            }
            "subscribe" => vec![json!({"type": "challenge", "nonce": B64.encode([9u8; 32])})],
            "auth" => {
                let mut state = state.lock().unwrap();
                state.subscriptions += 1;
                let mut replies = vec![json!({"type": "ok"})];
                replies.extend(state.waiting.iter().map(|(id, ciphertext)| {
                    json!({"type": "envelope", "id": id, "ciphertext": ciphertext, "ts": 1})
                }));
                replies
            }
            "ack" => {
                let mut state = state.lock().unwrap();
                state.waiting.retain(|(id, _)| frame["id"] != **id);
                Vec::new()
            }
            "publish" => {
                let id = frame["request_id"].as_str().unwrap();
                let mut state = state.lock().unwrap();
                state.published.push(id.into());
                if state.holds_receipts {
                    continue;
                }
                vec![json!({"type": "published", "id": "1", "request_id": id})]
            }
            _ => Vec::new(),
        };
        for reply in replies {
            if socket.send(Message::Text(reply.to_string())).await.is_err() {
                return;
            }
        }
    }
}

pub(super) async fn eventually(what: &str, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
