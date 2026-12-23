// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One group relay connection's sessions: connect, register if a
//! registration is queued, authenticate, then serve [`Connection`] requests
//! until the socket fails, and reconnect with backoff.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use futures_util::{SinkExt, StreamExt};
use pigeon_core::wire_proto as proto;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::timeout;

use super::admission;
use super::connection::{Access, Connection, Resync, Step};
use super::coordinator;
use super::plan::{Effect, EffectAction};
use super::wire::{self, ClientFrame, ServerFrame, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION};
use super::{Reconciled, Shared};
use crate::client::Disposition;
use crate::relay::{
    back_off, heartbeat, host, open, ping, GroupRelayState, Socket, HANDSHAKE_TIMEOUT,
    INITIAL_BACKOFF,
};

const CAPACITY: &str = "capacity";

/// Why a session failed.
enum Failure {
    /// The relay has no room for the group.
    Full(String),
    Other(String),
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

/// Why a session ended without failing.
enum End {
    /// The reconcile loop dropped this connection.
    Closed,
    /// A registration must run before authentication: start over now.
    Handshake,
}

/// Runs sessions for `connection` until the reconcile loop drops it.
pub(super) async fn supervise(
    mut connection: Connection,
    mut reconciles: UnboundedReceiver<Reconciled>,
    shared: Shared,
) {
    let mut backoff = INITIAL_BACKOFF;
    let show = |connection: &Connection, state| shared.show(&connection.target, state);
    show(&connection, GroupRelayState::Connecting);
    loop {
        while let Ok(reconciled) = reconciles.try_recv() {
            connection.sync(reconciled.target, reconciled.effects);
        }
        retire(&mut connection, &shared);
        let mut authenticated = false;
        let ended = serve(
            &mut connection,
            &mut reconciles,
            &shared,
            &mut authenticated,
        )
        .await;
        connection.disconnected();
        retire(&mut connection, &shared);
        match ended {
            Ok(End::Closed) => return,
            Ok(End::Handshake) => continue,
            Err(failure) => {
                let relay = host(&connection.target.relay_url);
                let state = match failure {
                    Failure::Full(why) => {
                        shared.status(format!(
                            "group relay {relay} is at capacity; it will be tried again: {why}"
                        ));
                        GroupRelayState::Full
                    }
                    Failure::Other(reason) => {
                        shared.status(format!("group relay {relay} offline: {reason}"));
                        GroupRelayState::Offline { reason }
                    }
                };
                show(&connection, state);
                if authenticated {
                    backoff = INITIAL_BACKOFF;
                }
                back_off(&mut backoff).await;
            }
        }
    }
}

async fn serve(
    connection: &mut Connection,
    reconciles: &mut UnboundedReceiver<Reconciled>,
    shared: &Shared,
    authenticated: &mut bool,
) -> Result<End, Failure> {
    let mut socket = open(
        &connection.target.endpoint,
        &shared.tls,
        wire::MAX_FRAME_BYTES,
    )
    .await?;
    let protocol = hello(&mut socket).await?;
    connection.negotiated(protocol);
    let registration = connection.take_registration();
    let target = &connection.target;
    if let Some(effect) = &registration {
        shared.show(target, GroupRelayState::Registering);
        register(&mut socket, effect).await?;
    }
    let access = authenticate(&mut socket, connection, shared).await?;
    connection.connected(access);
    *authenticated = true;
    if connection.is_shut_out() {
        close_former_mailbox(connection, shared)?;
    }
    shared.show(&connection.target, GroupRelayState::Online);
    if let Some(effect) = registration {
        delivered(shared, &effect)?;
        connection.registered();
    }

    let mut heartbeat = heartbeat();
    let mut last_seen = Instant::now();
    loop {
        let next = connection.next();
        retire(connection, shared);
        if let Some(operation) = next {
            send(&mut socket, &connection.frame(&operation)).await?;
        }
        tokio::select! {
            _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
            reconciled = reconciles.recv() => {
                let Some(reconciled) = reconciled else { return Ok(End::Closed) };
                if connection.sync(reconciled.target, reconciled.effects) == Resync::Handshake {
                    return Ok(End::Handshake);
                }
                // A recovery's connection becomes the group's own only once
                // the core moved the group, after it authenticated.
                if !connection.catching_up() {
                    confirm_authorization(connection, shared)?;
                }
            }
            frame = socket.next() => {
                let frame = frame
                    .ok_or_else(|| "connection closed".to_owned())?
                    .map_err(|e| e.to_string())?;
                last_seen = Instant::now();
                if let Some(frame) = wire::parse(&frame)? {
                    handle(connection, frame, shared)?;
                }
            }
        }
    }
}

/// Sends `hello` and returns the protocol the relay chose, 9 or 10.
pub(super) async fn hello(socket: &mut Socket) -> Result<u32, String> {
    send(socket, &ClientFrame::hello()).await?;
    match handshake_frame(socket).await? {
        ServerFrame::Compatible {
            protocol_version, ..
        } if (MIN_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&protocol_version) => {
            Ok(protocol_version)
        }
        ServerFrame::Compatible {
            protocol_version, ..
        }
        | ServerFrame::Incompatible {
            protocol_version, ..
        } => Err(format!(
            "group relay speaks protocol {protocol_version}, this client {MIN_PROTOCOL_VERSION}–{PROTOCOL_VERSION}; one of them needs updating"
        )),
        other => Err(unexpected("compatible", &other)),
    }
}

/// Acknowledges every live item the connection retired unsent.
fn retire(connection: &mut Connection, shared: &Shared) {
    for effect in connection.take_retired() {
        if let Err(error) = delivered(shared, &effect) {
            shared.status(error);
        }
    }
}

fn handle(connection: &mut Connection, frame: ServerFrame, shared: &Shared) -> Result<(), String> {
    match connection
        .on_frame(frame)
        .map_err(|unexpected| unexpected.0)?
    {
        Step::Nothing => Ok(()),
        Step::Signal(ciphertext) => {
            apply_signals(connection, shared, vec![ciphertext]);
            Ok(())
        }
        Step::Apply(entries) => {
            let last = entries.last().map(|entry| entry.sequence);
            let coordination_id = connection.target.coordination_id;
            let is_former = connection.target.is_former;
            for entry in entries {
                let disposition = shared.client.lock().unwrap().apply_group_entry(
                    &coordination_id,
                    is_former,
                    entry.sequence,
                    entry.ciphertext,
                );
                if disposition == Disposition::Retry {
                    shared.core_changed();
                    return Err(
                        "the core could not apply a group message; fetching it again".into(),
                    );
                }
            }
            connection.applied(last);
            let held = connection.take_held_signals();
            apply_signals(connection, shared, held);
            if last.is_some() {
                shared.core_changed();
            }
            Ok(())
        }
        Step::Delivered(effect) => delivered(shared, &effect).inspect_err(|_| {
            connection.restore(effect.clone());
        }),
        Step::Receipt { effect, receipt } => {
            coordinator::ordered(connection, shared, &effect, &receipt).inspect_err(|_| {
                connection.restore(effect.clone());
            })
        }
        Step::Candidates {
            after,
            candidates,
            fetch,
        } => {
            coordinator::apply_page(connection, shared, after, &candidates, fetch.as_ref())
                .inspect_err(|_| {
                    if let Some(effect) = &fetch {
                        connection.restore(effect.clone());
                    }
                })?;
            if connection.catching_up() && candidates.is_empty() {
                return Err(
                    "the relay replaced this device's group capability and its coordinator log \
                     holds no newer commit yet; trying again"
                        .into(),
                );
            }
            Ok(())
        }
    }
}

fn apply_signals(connection: &Connection, shared: &Shared, signals: Vec<Vec<u8>>) {
    let coordination_id = connection.target.coordination_id;
    for ciphertext in signals {
        shared.client.lock().unwrap().apply_group_signal(
            &coordination_id,
            connection.target.is_former,
            ciphertext,
        );
        shared.core_changed();
    }
}

/// Acknowledges an item the relay stored.
pub(super) fn delivered(shared: &Shared, effect: &Effect) -> Result<(), String> {
    shared
        .client
        .lock()
        .unwrap()
        .group_item_delivered(&effect.id)
        .map_err(|error| format!("the core did not record a delivered group item: {error}"))?;
    shared.core_changed();
    Ok(())
}

async fn register(socket: &mut Socket, effect: &Effect) -> Result<(), Failure> {
    let EffectAction::Register(registration) = &effect.action else {
        unreachable!("take_registration returns registrations only");
    };
    send(socket, &ClientFrame::register(registration, None)).await?;
    match handshake_frame(socket).await? {
        ServerFrame::Registered => Ok(()),
        ServerFrame::RegistrationChallenge { nonce, difficulty } => {
            let solution = solve(registration, nonce, difficulty).await?;
            send(socket, &ClientFrame::register(registration, Some(solution))).await?;
            match handshake_frame(socket).await? {
                ServerFrame::Registered => Ok(()),
                other => Err(refused("registered", &other)),
            }
        }
        other => Err(refused("registered", &other)),
    }
}

/// Finds the admission work off the async threads, and stops it when the
/// session is dropped.
async fn solve(
    registration: &proto::GroupRelayRegistration,
    nonce: [u8; 32],
    difficulty: u8,
) -> Result<[u8; 8], String> {
    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let transcript = admission::transcript(registration)
        .map_err(|_| "the core's group registration has malformed ids or keys".to_string())?;
    let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
    let flag = cancel.0.clone();
    tokio::task::spawn_blocking(move || admission::solve(&transcript, &nonce, difficulty, &flag))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|_| "admission work was cancelled".to_string())
}

async fn authenticate(
    socket: &mut Socket,
    connection: &mut Connection,
    shared: &Shared,
) -> Result<Access, Failure> {
    let target = &connection.target;
    send(
        socket,
        &ClientFrame::authenticate(&target.coordination_id, &target.capability_id),
    )
    .await?;
    let nonce = match handshake_frame(socket).await? {
        ServerFrame::Challenge { nonce } => nonce,
        // The relay has forgotten this capability of a mailbox the group left.
        ServerFrame::Error { message } if target.is_former && message != CAPACITY => {
            return Ok(Access::CatchUp)
        }
        other => return Err(refused("challenge", &other)),
    };
    let signature = shared
        .client
        .lock()
        .unwrap()
        .sign_group_relay_challenge(target.group_id, target.coordination_id, nonce)
        .map_err(|error| format!("cannot sign the group relay challenge: {error}"))?;
    send(socket, &ClientFrame::auth(signature.as_bytes())).await?;
    match handshake_frame(socket).await? {
        ServerFrame::Ok => {
            confirm_authorization(connection, shared)?;
            Ok(Access::Full)
        }
        ServerFrame::Replaced => Ok(Access::CatchUp),
        other => Err(refused("ok", &other)),
    }
}

/// Gives up a mailbox the group left once the relay gives this device no more of
/// its messages, because a device lost with it replaced its capabilities.
fn close_former_mailbox(connection: &Connection, shared: &Shared) -> Result<(), String> {
    let target = &connection.target;
    shared
        .client
        .lock()
        .unwrap()
        .close_former_mailbox(target.group_id, target.coordination_id)
        .map_err(|error| format!("cannot give up the group's old mailbox: {error}"))?;
    shared.core_changed();
    Ok(())
}

/// Tells the core, once per session that needs it, that the relay accepted
/// this connection's capability.
pub(super) fn confirm_authorization(
    connection: &mut Connection,
    shared: &Shared,
) -> Result<(), String> {
    if connection.needs_confirmation() {
        let target = &connection.target;
        shared
            .client
            .lock()
            .unwrap()
            .confirm_group_relay_authorization(target.group_id, target.capability_id)
            .map_err(|error| {
                format!("the core did not confirm the group relay capability: {error}")
            })?;
        connection.confirmed();
        shared.core_changed();
    }
    Ok(())
}

/// Describes a refused handshake step.
fn refused(wanted: &str, frame: &ServerFrame) -> Failure {
    let why = unexpected(wanted, frame);
    match frame {
        ServerFrame::Error { message } if message == CAPACITY => Failure::Full(why),
        _ => Failure::Other(why),
    }
}

pub(super) fn unexpected(wanted: &str, frame: &ServerFrame) -> String {
    match frame {
        ServerFrame::Error { message } => format!("expected {wanted}, group relay said {message}"),
        other => format!("expected {wanted}, group relay sent {}", other.kind()),
    }
}

pub(super) async fn send(socket: &mut Socket, frame: &ClientFrame) -> Result<(), String> {
    socket
        .send(frame.to_message())
        .await
        .map_err(|e| e.to_string())
}

/// The next handshake frame within the handshake deadline. A `wake` is
/// skipped: the first fetch after authentication reads everything anyway. So
/// is a `signal`, which can reach a session before its `ok`.
pub(super) async fn handshake_frame(socket: &mut Socket) -> Result<ServerFrame, String> {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let frame = timeout(remaining, socket.next())
            .await
            .map_err(|_| "group relay did not answer".to_string())?
            .ok_or("connection closed")?
            .map_err(|e| e.to_string())?;
        match wire::parse(&frame)? {
            Some(ServerFrame::Wake | ServerFrame::Signal { .. }) | None => {}
            Some(frame) => return Ok(frame),
        }
    }
}
