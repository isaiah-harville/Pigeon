// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! WebSocket plumbing shared by the mailbox (`/ws`), group (`/group/ws`), and
//! blob (`/blob/ws`) endpoints: admission, the upgrade, per-connection and
//! relay-wide inbound limits, the bounded writer task, and the handshake
//! deadline.
//!
//! The upgrade is done here rather than through axum's `WebSocketUpgrade`
//! because axum fixes a socket's message limit at upgrade time. A group socket
//! needs a small limit until it authenticates and a large one after, so the
//! limit is enforced on the bytes read below tungstenite (see `inbound`).

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use serde::Serialize;
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::{timeout_at, Duration, Instant};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
pub use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::app::SUBSCRIBER_CHANNEL_CAPACITY;
use crate::socket_admission::{client_ip, SocketAdmission};

mod handshake;
mod inbound;

use inbound::{InboundBudget, LimitedRead};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

type Stream = WebSocketStream<LimitedRead<TokioIo<hyper::upgrade::Upgraded>>>;

/// The largest message a socket accepts before and after it authenticates.
#[derive(Clone, Copy, Debug)]
pub struct FrameLimits {
    pub before_auth: usize,
    pub after_auth: usize,
}

pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
}

/// An upgraded connection, not yet split into its reader and writer.
pub struct Upgraded {
    stream: Stream,
    budget: Arc<InboundBudget>,
    limits: FrameLimits,
}

#[derive(Clone)]
pub struct SocketLimits {
    pub slots: Arc<Semaphore>,
    /// Bytes of partly received messages that sockets may hold beyond their
    /// pre-authentication limit, shared across the relay.
    pub inbound_bytes: Arc<Semaphore>,
    pub admission: SocketAdmission,
    pub trusted_proxy_ip: Option<IpAddr>,
}

impl SocketLimits {
    /// Takes a global slot and a per-address slot, then upgrades. Both slots
    /// are held until `handle` returns.
    pub fn upgrade<F, Fut>(
        &self,
        request: Request,
        connection: Option<ConnectInfo<SocketAddr>>,
        limits: FrameLimits,
        handle: F,
    ) -> Response
    where
        F: FnOnce(Upgraded, IpAddr) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (mut parts, _) = request.into_parts();
        let Some((accept, on_upgrade)) = handshake::accept(&mut parts) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let peer_ip = client_ip(
            connection.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |value| value.0.ip()),
            &parts.headers,
            self.trusted_proxy_ip,
        );
        let Some(ip_slot) = self.admission.acquire(peer_ip) else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let inbound_bytes = self.inbound_bytes.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ip_slot = ip_slot;
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let budget = Arc::new(InboundBudget::new(inbound_bytes, limits.before_auth));
            let io = LimitedRead::new(TokioIo::new(upgraded), budget.clone());
            let config = WebSocketConfig {
                max_message_size: Some(limits.after_auth),
                max_frame_size: Some(limits.after_auth),
                ..WebSocketConfig::default()
            };
            let stream = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
            let upgraded = Upgraded {
                stream,
                budget,
                limits,
            };
            handle(upgraded, peer_ip).await;
        });
        handshake::switching_protocols(accept)
    }
}

/// The read half of a socket whose writes go through a bounded channel, so the
/// relay never buffers for a client that stops draining. Dropping it stops the
/// writer.
pub struct Socket {
    rx: SplitStream<Stream>,
    writer: JoinHandle<()>,
    handshake_deadline: Instant,
    budget: Arc<InboundBudget>,
    limits: FrameLimits,
}

impl Socket {
    pub fn split<M: Serialize + Send + 'static>(upgraded: Upgraded) -> (Self, mpsc::Sender<M>) {
        Self::split_encoded(upgraded, SUBSCRIBER_CHANNEL_CAPACITY, |message: M| {
            serde_json::to_string(&message).ok().map(Message::Text)
        })
    }

    /// Like `split`, for a socket that also sends binary frames: `encode`
    /// turns each queued item into a frame, and at most `capacity` items wait.
    pub fn split_encoded<M: Send + 'static>(
        upgraded: Upgraded,
        capacity: usize,
        encode: fn(M) -> Option<Message>,
    ) -> (Self, mpsc::Sender<M>) {
        let (mut socket_tx, rx) = upgraded.stream.split();
        let (tx, mut outbound) = mpsc::channel::<M>(capacity);
        let writer = tokio::spawn(async move {
            while let Some(message) = outbound.recv().await {
                let Some(frame) = encode(message) else {
                    continue;
                };
                if socket_tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        let socket = Self {
            rx,
            writer,
            handshake_deadline: Instant::now() + HANDSHAKE_TIMEOUT,
            budget: upgraded.budget,
            limits: upgraded.limits,
        };
        (socket, tx)
    }

    /// Returns the next text frame, skipping other non-close frames. Returns
    /// `None` when the socket closes or fails, when a message exceeds the
    /// limit for the connection's authentication state, when the relay-wide
    /// inbound budget stays exhausted, or when an unauthenticated connection
    /// passes its handshake deadline. The caller has finished with the
    /// previous frame when it asks for the next, so its bytes are released
    /// then.
    pub async fn next_text(&mut self, authenticated: bool) -> Option<String> {
        let limit = if authenticated {
            self.limits.after_auth
        } else {
            self.limits.before_auth
        };
        loop {
            if let Frame::Text(text) = self.next_frame(limit, authenticated).await? {
                return Some(text);
            }
        }
    }

    /// Returns the next text or binary frame, skipping control frames, on the
    /// same terms as `next_text`. `limit` caps the raw bytes of this message,
    /// frame header included; bytes above the pre-authentication limit come
    /// from the relay-wide budget. The handshake deadline applies until
    /// `past_handshake`.
    pub async fn next_frame(&mut self, limit: usize, past_handshake: bool) -> Option<Frame> {
        self.budget.set_limit(limit);
        loop {
            self.budget.release();
            let next = if past_handshake {
                self.rx.next().await
            } else {
                timeout_at(self.handshake_deadline, self.rx.next())
                    .await
                    .ok()?
            };
            match next? {
                Ok(Message::Text(text)) => return Some(Frame::Text(text)),
                Ok(Message::Binary(bytes)) => return Some(Frame::Binary(bytes)),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.writer.abort();
        self.budget.release();
    }
}
