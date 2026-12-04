// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! WebSocket plumbing shared by the mailbox (`/ws`) and group (`/group/ws`)
//! endpoints: admission, the bounded writer task, and the handshake deadline.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::{timeout_at, Duration, Instant};

use crate::app::SUBSCRIBER_CHANNEL_CAPACITY;
use crate::socket_admission::{client_ip, SocketAdmission};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct SocketLimits {
    pub slots: Arc<Semaphore>,
    pub admission: SocketAdmission,
    pub trusted_proxy_ip: Option<IpAddr>,
}

impl SocketLimits {
    /// Takes a global slot and a per-address slot, then upgrades. Both slots
    /// are held until `handle` returns.
    pub fn upgrade<F, Fut>(
        &self,
        ws: WebSocketUpgrade,
        connection: Option<ConnectInfo<SocketAddr>>,
        headers: &HeaderMap,
        max_message_size: usize,
        handle: F,
    ) -> Response
    where
        F: FnOnce(WebSocket, IpAddr) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let peer_ip = client_ip(
            connection.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |value| value.0.ip()),
            headers,
            self.trusted_proxy_ip,
        );
        let Some(ip_slot) = self.admission.acquire(peer_ip) else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        ws.max_message_size(max_message_size)
            .on_upgrade(move |socket| async move {
                let _slot = slot;
                let _ip_slot = ip_slot;
                handle(socket, peer_ip).await;
            })
            .into_response()
    }
}

/// The read half of a socket whose writes go through a bounded channel, so the
/// relay never buffers for a client that stops draining. Dropping it stops the
/// writer.
pub struct Socket {
    rx: SplitStream<WebSocket>,
    writer: JoinHandle<()>,
    handshake_deadline: Instant,
}

impl Socket {
    pub fn split<M: Serialize + Send + 'static>(socket: WebSocket) -> (Self, mpsc::Sender<M>) {
        let (mut socket_tx, rx) = socket.split();
        let (tx, mut outbound) = mpsc::channel::<M>(SUBSCRIBER_CHANNEL_CAPACITY);
        let writer = tokio::spawn(async move {
            while let Some(message) = outbound.recv().await {
                let Ok(text) = serde_json::to_string(&message) else {
                    continue;
                };
                if socket_tx.send(Message::Text(text)).await.is_err() {
                    break;
                }
            }
        });
        let socket = Self {
            rx,
            writer,
            handshake_deadline: Instant::now() + HANDSHAKE_TIMEOUT,
        };
        (socket, tx)
    }

    /// Returns the next text frame, skipping other non-close frames. Returns
    /// `None` when the socket closes or fails, or when an unauthenticated
    /// connection passes its handshake deadline.
    pub async fn next_text(&mut self, authenticated: bool) -> Option<String> {
        loop {
            let next = if authenticated {
                self.rx.next().await
            } else {
                timeout_at(self.handshake_deadline, self.rx.next())
                    .await
                    .ok()?
            };
            match next? {
                Ok(Message::Text(text)) => return Some(text),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.writer.abort();
    }
}
