// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! WebSocket plumbing shared by the mailbox (`/ws`), group (`/group/ws`), and
//! blob (`/blob/ws`) endpoints: admission, the upgrade, per-connection and
//! relay-wide inbound and outbound limits, the writer task, and the deadlines
//! that close a connection whose client is gone.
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
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, timeout, Duration, Instant};
use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};
use tokio_tungstenite::tungstenite::protocol::frame::Frame as WireFrame;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::proxy::TrustedProxies;
use crate::source::{Source, Sources};

mod activity;
mod handshake;
mod inbound;
mod listener;
pub mod outbound;

use activity::Activity;
use inbound::{InboundBudget, LimitedRead};
pub use listener::listen;
use outbound::{Outbound, Outbox, SharedBudget};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

/// How long the network may take none of a waiting frame before the client
/// counts as gone. A slow client that keeps reading never reaches it.
const WRITE_STALL: Duration = Duration::from_secs(60);

/// The largest WebSocket frame the relay sends. A longer message goes out as
/// several. tungstenite copies each frame into a buffer it keeps for the life
/// of the socket, so one whole group page would hold megabytes on a socket
/// that has long since read it.
const FRAGMENT_BYTES: usize = 64 * 1024;

/// How long a closing connection may take to accept its close frame.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

type Stream = WebSocketStream<LimitedRead<TokioIo<hyper::upgrade::Upgraded>>>;

/// The largest message a socket accepts before and after it authenticates,
/// and how long an authenticated client may send nothing, not even a ping.
#[derive(Clone, Copy, Debug)]
pub struct FrameLimits {
    pub before_auth: usize,
    pub after_auth: usize,
    pub idle: Option<Duration>,
}

pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
}

/// An upgraded connection, not yet split into its reader and writer.
pub struct Upgraded {
    stream: Stream,
    budget: Arc<InboundBudget>,
    outbound: SharedBudget,
    activity: Arc<Activity>,
    limits: FrameLimits,
}

#[derive(Clone)]
pub struct SocketLimits {
    pub slots: Arc<Semaphore>,
    /// Bytes of partly received messages that sockets may hold beyond their
    /// pre-authentication limit, shared across the relay.
    pub inbound_bytes: Arc<Semaphore>,
    /// Bytes of the largest queued replies, shared across the relay (see
    /// `outbound`).
    pub outbound_bytes: Arc<Semaphore>,
    pub sources: Sources,
    pub trusted_proxies: TrustedProxies,
}

impl SocketLimits {
    /// Takes a global slot and one of the source's, then upgrades. `handle` holds
    /// the source's slot for as long as it keeps the `Source`.
    pub fn upgrade<F, Fut>(
        &self,
        request: Request,
        connection: Option<ConnectInfo<SocketAddr>>,
        limits: FrameLimits,
        handle: F,
    ) -> Response
    where
        F: FnOnce(Upgraded, Source) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (mut parts, _) = request.into_parts();
        let Some((accept, on_upgrade)) = handshake::accept(&mut parts) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let peer = connection.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |value| value.0.ip());
        let client_ip = self.trusted_proxies.client_ip(peer, &parts.headers);
        let Some(source) = self.sources.open_socket(client_ip) else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let inbound_bytes = self.inbound_bytes.clone();
        let outbound = SharedBudget {
            source: source.outbound_bytes(),
            relay: self.outbound_bytes.clone(),
        };
        tokio::spawn(async move {
            let _slot = slot;
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let budget = Arc::new(InboundBudget::new(inbound_bytes, limits.before_auth));
            let activity = Arc::new(Activity::new());
            let io = LimitedRead::new(TokioIo::new(upgraded), budget.clone(), activity.clone());
            let config = WebSocketConfig {
                max_message_size: Some(limits.after_auth),
                max_frame_size: Some(limits.after_auth),
                ..WebSocketConfig::default()
            };
            let stream = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
            let upgraded = Upgraded {
                stream,
                budget,
                outbound,
                activity,
                limits,
            };
            handle(upgraded, source).await;
        });
        handshake::switching_protocols(accept)
    }
}

/// The read half of a socket whose writes go through an `Outbox`. Dropping it
/// stops the writer.
pub struct Socket {
    rx: SplitStream<Stream>,
    writer: JoinHandle<()>,
    handshake_deadline: Instant,
    budget: Arc<InboundBudget>,
    activity: Arc<Activity>,
    limits: FrameLimits,
}

impl Socket {
    pub fn split(upgraded: Upgraded) -> (Self, Outbox) {
        let (sink, rx) = upgraded.stream.split();
        let (outbox, outbound) = outbound::channel(upgraded.outbound);
        let socket = Self {
            rx,
            writer: tokio::spawn(write(sink, outbound, upgraded.activity.clone())),
            handshake_deadline: Instant::now() + HANDSHAKE_TIMEOUT,
            budget: upgraded.budget,
            activity: upgraded.activity,
            limits: upgraded.limits,
        };
        (socket, outbox)
    }

    /// Returns the next text frame, skipping other non-close frames. Returns
    /// `None` when the socket closes or fails, when a message exceeds the
    /// limit for the connection's authentication state, when the relay-wide
    /// inbound budget stays exhausted, when the writer has stopped, when an
    /// authenticated client is idle too long, or when an unauthenticated one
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
            if self.writer.is_finished() {
                return None;
            }
            let expired = async {
                if !past_handshake {
                    sleep_until(self.handshake_deadline).await;
                } else if let Some(idle) = self.limits.idle {
                    self.activity.read.quiet_for(idle).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let next = tokio::select! {
                next = self.rx.next() => next,
                _ = &mut self.writer => return None,
                () = expired => return None,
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

/// Writes queued frames until the socket closes, the outbox asks to close it,
/// or the client stops taking bytes.
async fn write(
    mut sink: SplitSink<Stream, Message>,
    mut outbound: Outbound,
    activity: Arc<Activity>,
) {
    while let Some((frame, _room)) = outbound.next().await {
        let written = tokio::select! {
            sent = send(&mut sink, frame) => sent,
            () = outbound.closing() => false,
            () = activity.written.quiet_for(WRITE_STALL) => false,
        };
        if !written {
            break;
        }
    }
    let _ = timeout(CLOSE_TIMEOUT, sink.close()).await;
}

/// Returns whether the whole message was sent.
async fn send(sink: &mut SplitSink<Stream, Message>, message: Message) -> bool {
    let (kind, payload) = match message {
        Message::Text(text) if text.len() > FRAGMENT_BYTES => (Data::Text, text.into_bytes()),
        Message::Binary(bytes) if bytes.len() > FRAGMENT_BYTES => (Data::Binary, bytes),
        small => return sink.send(small).await.is_ok(),
    };
    let last = (payload.len() - 1) / FRAGMENT_BYTES;
    for (index, fragment) in payload.chunks(FRAGMENT_BYTES).enumerate() {
        let kind = if index == 0 { kind } else { Data::Continue };
        let frame = WireFrame::message(fragment.to_vec(), OpCode::Data(kind), index == last);
        if sink.send(Message::Frame(frame)).await.is_err() {
            return false;
        }
    }
    true
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.writer.abort();
        self.budget.release();
    }
}
