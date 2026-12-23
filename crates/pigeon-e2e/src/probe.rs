// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use pigeon_client::relay::wire::{self, ClientFrame, ServerFrame};
use pigeon_client::tls::ClientConfig;
use tokio_tungstenite::Connector;

use crate::{DEADLINE, Peer};

/// Subscribes to `peer`'s mailbox as `peer`, takes the first envelope the
/// relay hands over, and hangs up without acking it: a client that died
/// before its ack. Returns the decoded frame for the caller to apply.
pub fn take_envelope_without_ack(peer: &Peer, relay_url: &str, tls: Arc<ClientConfig>) -> Vec<u8> {
    envelope_within(peer, relay_url, tls, DEADLINE)
        .expect("the relay handed over an envelope in time")
}

/// Like [`take_envelope_without_ack`], but gives up after `wait` and returns
/// `None`: the relay holds nothing for `peer`'s mailbox, since it hands over
/// what it stores as soon as the mailbox is authenticated.
pub fn envelope_within(
    peer: &Peer,
    relay_url: &str,
    tls: Arc<ClientConfig>,
    wait: Duration,
) -> Option<Vec<u8>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start the probe's runtime");
    runtime.block_on(async {
        tokio::time::timeout(wait, take(peer, relay_url, tls))
            .await
            .ok()
    })
}

async fn take(peer: &Peer, relay_url: &str, tls: Arc<ClientConfig>) -> Vec<u8> {
    let (mut socket, _) = tokio_tungstenite::connect_async_tls_with_config(
        relay_url,
        None,
        false,
        Some(Connector::Rustls(tls)),
    )
    .await
    .expect("connect to the relay");
    socket
        .send(ClientFrame::hello().to_message())
        .await
        .unwrap();
    expect_frame(&mut socket, |frame| match frame {
        ServerFrame::Compatible { .. } => Some(()),
        _ => None,
    })
    .await;
    let mailbox = peer.client().mailbox_address();
    socket
        .send(ClientFrame::subscribe(&mailbox).to_message())
        .await
        .unwrap();
    let nonce = expect_frame(&mut socket, |frame| match frame {
        ServerFrame::Challenge { nonce } => Some(nonce),
        _ => None,
    })
    .await;
    let auth = {
        let client = peer.client();
        ClientFrame::auth(
            &client.public_identity(),
            &client.sign_relay_challenge(&nonce).expect("the root key"),
        )
        .to_message()
    };
    socket.send(auth).await.unwrap();
    expect_frame(&mut socket, |frame| match frame {
        ServerFrame::Ok { .. } => Some(()),
        _ => None,
    })
    .await;
    let ciphertext = expect_frame(&mut socket, |frame| match frame {
        ServerFrame::Envelope { ciphertext, .. } => Some(ciphertext),
        _ => None,
    })
    .await;
    B64.decode(ciphertext).expect("base64 envelope")
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Reads frames until `wanted` picks one out; a relay error fails the probe.
async fn expect_frame<T>(socket: &mut Socket, wanted: impl Fn(ServerFrame) -> Option<T>) -> T {
    loop {
        let message = socket
            .next()
            .await
            .expect("the relay kept the connection open")
            .expect("a WebSocket frame");
        match wire::parse(&message).expect("a well-formed relay frame") {
            Some(ServerFrame::Error { message, .. }) => {
                panic!("relay refused the probe: {message}")
            }
            Some(frame) => {
                if let Some(value) = wanted(frame) {
                    return value;
                }
            }
            None => {}
        }
    }
}
