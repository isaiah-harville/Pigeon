// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One invite inbox reader and one relay's publisher, each reconnecting
//! with backoff until the reconcile loop stops it.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use futures_util::StreamExt;
use tokio::sync::watch;
use tokio::time::sleep_until;

use super::{Inbox, Publish, Shared};
use crate::client::Disposition;
use crate::relay::wire::{ClientFrame, ServerFrame};
use crate::relay::{
    back_off, connect, heartbeat, host, next_frame, ping, received, send, unexpected, Socket,
    Update, INITIAL_BACKOFF,
};

/// How long the relay has to confirm a publish, as the app waits.
const RECEIPT_TIMEOUT: Duration = Duration::from_secs(30);
/// A connection healthy this long reconnects promptly after it fails.
const HEALTHY: Duration = Duration::from_secs(60);

/// Reads `inbox` until the reconcile loop stops this task.
pub(super) async fn read(inbox: Inbox, shared: Shared) {
    let relay = host(&inbox.relay_url).to_owned();
    let mut backoff = INITIAL_BACKOFF;
    loop {
        let started = Instant::now();
        if let Err(error) = serve_inbox(&inbox, &shared).await {
            shared.status(format!("invite inbox on {relay} offline: {error}"));
        }
        if started.elapsed() > HEALTHY {
            backoff = INITIAL_BACKOFF;
        }
        back_off(&mut backoff).await;
    }
}

async fn serve_inbox(inbox: &Inbox, shared: &Shared) -> Result<(), String> {
    let (mut socket, _) = connect(&inbox.endpoint, &shared.tls).await?;
    send(&mut socket, &ClientFrame::invite_subscribe(&inbox.address)).await?;
    let nonce = match next_frame(&mut socket).await? {
        ServerFrame::Challenge { nonce } => nonce,
        other => return Err(unexpected("challenge", other)),
    };
    let signature = shared
        .client
        .lock()
        .unwrap()
        .sign_invite_challenge(&inbox.key, &nonce)
        .map_err(|error| error.to_string())?;
    send(&mut socket, &ClientFrame::auth(&inbox.key, &signature)).await?;
    match next_frame(&mut socket).await? {
        ServerFrame::Ok {} => {}
        other => return Err(unexpected("ok", other)),
    }
    shared.status(format!(
        "reading an invite inbox on {}",
        host(&inbox.relay_url)
    ));
    let mut heartbeat = heartbeat();
    let mut last_seen = Instant::now();
    loop {
        tokio::select! {
            _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
            frame = socket.next() => {
                if let Some(ServerFrame::Envelope { id, ciphertext }) =
                    received(frame, &mut last_seen)?
                {
                    consume(&mut socket, inbox, &id, &ciphertext, shared).await?;
                }
            }
        }
    }
}

/// Hands one envelope to the core, and deletes the relay copy once the core
/// is done with it. A local failure ends the session, so the relay sends the
/// envelope again after the reconnect.
async fn consume(
    socket: &mut Socket,
    inbox: &Inbox,
    id: &str,
    ciphertext: &str,
    shared: &Shared,
) -> Result<(), String> {
    let disposition = match B64.decode(ciphertext) {
        Ok(ciphertext) => {
            let request_id = format!("invite-{}-{id}", hex::encode(inbox.address));
            shared
                .client
                .lock()
                .unwrap()
                .apply_invite_envelope(&inbox.key, ciphertext, &request_id)
        }
        Err(_) => Disposition::Consumed,
    };
    if disposition == Disposition::Retry {
        return Err("could not apply an invite envelope yet".into());
    }
    send(socket, &ClientFrame::Ack { id }).await?;
    let _ = shared.updates.send(Update::EventsReady);
    (shared.core_changed)();
    Ok(())
}

/// Publishes the envelopes queued for `endpoint`, one at a time, until the
/// reconcile loop drops the queue.
pub(super) async fn publish(
    endpoint: String,
    mut queue: watch::Receiver<Vec<Publish>>,
    shared: Shared,
) {
    let relay = host(&endpoint).to_owned();
    let mut backoff = INITIAL_BACKOFF;
    // Items the relay stored and the core forgot, which a queue sent before
    // the core forgot them may still list.
    let mut stored = HashSet::new();
    loop {
        let started = Instant::now();
        match serve_publisher(&endpoint, &mut queue, &shared, &mut stored).await {
            Ok(()) => return,
            Err(error) => shared.status(format!(
                "cannot deliver an invite envelope via {relay}: {error}"
            )),
        }
        if started.elapsed() > HEALTHY {
            backoff = INITIAL_BACKOFF;
        }
        back_off(&mut backoff).await;
    }
}

async fn serve_publisher(
    endpoint: &str,
    queue: &mut watch::Receiver<Vec<Publish>>,
    shared: &Shared,
    stored: &mut HashSet<String>,
) -> Result<(), String> {
    let (mut socket, _) = connect(endpoint, &shared.tls).await?;
    let mut heartbeat = heartbeat();
    let mut last_seen = Instant::now();
    let mut awaiting: Option<(String, tokio::time::Instant)> = None;
    loop {
        if awaiting.is_none() {
            let next = queue
                .borrow_and_update()
                .iter()
                .find(|publish| !stored.contains(&publish.item_id))
                .cloned();
            if let Some(next) = next {
                send(
                    &mut socket,
                    &ClientFrame::InvitePublish {
                        recipient: hex::encode(next.address),
                        ciphertext: &next.ciphertext,
                        request_id: &next.item_id,
                    },
                )
                .await?;
                awaiting = Some((next.item_id, tokio::time::Instant::now() + RECEIPT_TIMEOUT));
            }
        }
        let deadline = awaiting.as_ref().map(|(_, deadline)| *deadline);
        tokio::select! {
            _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
            changed = queue.changed(), if awaiting.is_none() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            _ = sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => {
                return Err("the relay did not confirm it".into());
            }
            frame = socket.next() => match received(frame, &mut last_seen)? {
                Some(ServerFrame::Published { request_id: Some(id) })
                    if awaiting.as_ref().is_some_and(|(item, _)| *item == id) =>
                {
                    shared
                        .client
                        .lock()
                        .unwrap()
                        .invite_delivered(&id)
                        .map_err(|error| error.to_string())?;
                    stored.insert(id);
                    awaiting = None;
                    (shared.core_changed)();
                }
                Some(ServerFrame::Error { message, .. }) => {
                    return Err(format!("the relay refused it: {message}"));
                }
                _ => {}
            }
        }
    }
}
