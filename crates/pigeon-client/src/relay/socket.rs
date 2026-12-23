// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Mailbox protocol sockets: open, negotiate, read and write frames, and
//! keep a connection alive.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rustls::ClientConfig;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tokio::time::{Interval, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use super::wire::{self, ClientFrame, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION, ServerFrame};
use super::{HANDSHAKE_TIMEOUT, IDLE_LIMIT, MAX_BACKOFF, PING_EVERY, Socket};
use crate::tls;

/// Why a relay connection could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// The relay speaks these mailbox protocols, and none this client does.
    Incompatible {
        min_protocol: u32,
        max_protocol: u32,
    },
    Failed(String),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incompatible {
                min_protocol,
                max_protocol,
            } => write!(
                f,
                "relay speaks protocol {min_protocol}–{max_protocol}, this client {MIN_PROTOCOL_VERSION}–{PROTOCOL_VERSION}; one of them needs updating"
            ),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<String> for LinkError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<LinkError> for String {
    fn from(error: LinkError) -> Self {
        error.to_string()
    }
}

pub(crate) async fn back_off(delay: &mut Duration) {
    sleep(*delay).await;
    *delay = (*delay * 2).min(MAX_BACKOFF);
}

pub(crate) fn heartbeat() -> Interval {
    let mut heartbeat = interval(PING_EVERY);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    heartbeat
}

/// Pings the relay, or gives up on a connection that has gone quiet.
pub(crate) async fn ping(socket: &mut Socket, last_seen: Instant) -> Result<(), String> {
    if last_seen.elapsed() > IDLE_LIMIT {
        return Err("relay stopped responding".into());
    }
    socket
        .send(Message::Ping(Vec::new()))
        .await
        .map_err(|e| e.to_string())
}

pub(crate) fn received(
    frame: Option<Result<Message, WsError>>,
    last_seen: &mut Instant,
) -> Result<Option<ServerFrame>, String> {
    let frame = frame
        .ok_or("connection closed")?
        .map_err(|e| e.to_string())?;
    *last_seen = Instant::now();
    wire::parse(&frame)
}

/// Opens a socket that refuses frames larger than any the relay sends, and
/// negotiates the mailbox protocol. Returns the socket and the protocol the
/// relay chose.
pub(crate) async fn connect(
    url: &str,
    tls: &Arc<ClientConfig>,
) -> Result<(Socket, u32), LinkError> {
    let mut socket = open(url, tls, wire::MAX_FRAME_BYTES).await?;
    send(&mut socket, &ClientFrame::hello()).await?;
    match next_frame(&mut socket).await? {
        ServerFrame::Compatible { protocol_version }
            if (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&protocol_version) =>
        {
            Ok((socket, protocol_version))
        }
        ServerFrame::Compatible { protocol_version } => Err(format!(
            "relay chose protocol {protocol_version}, which this client ({MIN_PROTOCOL_VERSION}–{PROTOCOL_VERSION}) did not offer"
        )
        .into()),
        ServerFrame::Incompatible {
            min_protocol_version,
            max_protocol_version,
        } => Err(LinkError::Incompatible {
            min_protocol: min_protocol_version,
            max_protocol: max_protocol_version,
        }),
        other => Err(unexpected("compatible", other).into()),
    }
}

/// Reads the next frame that is not a `signal`: one can reach a new
/// subscription before the relay's `ok`.
pub(crate) async fn next_reply(socket: &mut Socket) -> Result<ServerFrame, String> {
    loop {
        match next_frame(socket).await? {
            ServerFrame::Signal { .. } => {}
            frame => return Ok(frame),
        }
    }
}

/// Opens a TLS WebSocket that refuses frames over `max_frame_bytes`.
///
/// It connects on a thread of its own, because rustls checks a certificate
/// without yielding, and a system verifier may spend seconds in that check
/// downloading an intermediate certificate the relay did not send. On the
/// caller's runtime, one such relay would hold up all the others.
pub(crate) async fn open(
    url: &str,
    tls: &Arc<ClientConfig>,
    max_frame_bytes: usize,
) -> Result<Socket, String> {
    let (mut opened, opening) = oneshot::channel();
    let (runtime, relay, tls) = (Handle::current(), url.to_owned(), tls.clone());
    spawn_blocking(move || {
        runtime.block_on(async {
            let result = tokio::select! {
                result = handshake(&relay, tls, max_frame_bytes) => result,
                () = opened.closed() => return,
            };
            let _ = opened.send(result);
        });
    });
    timeout(HANDSHAKE_TIMEOUT, opening)
        .await
        .map_err(|_| "connection timed out")?
        .map_err(|_| "connection attempt stopped")?
}

async fn handshake(
    url: &str,
    tls: Arc<ClientConfig>,
    max_frame_bytes: usize,
) -> Result<Socket, String> {
    let config = WebSocketConfig {
        max_message_size: Some(max_frame_bytes),
        max_frame_size: Some(max_frame_bytes),
        ..WebSocketConfig::default()
    };
    let connector = Some(Connector::Rustls(tls));
    let (socket, _) =
        tokio_tungstenite::connect_async_tls_with_config(url, Some(config), false, connector)
            .await
            .map_err(|error| tls::connect_failure(host(url), &error))?;
    Ok(socket)
}

pub(crate) async fn send(socket: &mut Socket, frame: &ClientFrame<'_>) -> Result<(), String> {
    socket
        .send(frame.to_message())
        .await
        .map_err(|e| e.to_string())
}

pub(crate) fn unexpected(wanted: &str, frame: ServerFrame) -> String {
    match frame {
        ServerFrame::Error { message, .. } => format!("expected {wanted}, relay said {message}"),
        other => format!("expected {wanted}, relay sent {}", other.kind()),
    }
}

/// Reads the next relay frame within the handshake deadline.
pub(crate) async fn next_frame(socket: &mut Socket) -> Result<ServerFrame, String> {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let frame = timeout(remaining, socket.next())
            .await
            .map_err(|_| "relay did not answer".to_string())?
            .ok_or("connection closed")?
            .map_err(|e| e.to_string())?;
        if let Some(frame) = wire::parse(&frame)? {
            return Ok(frame);
        }
    }
}

pub fn host(url: &str) -> &str {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or(url)
}
