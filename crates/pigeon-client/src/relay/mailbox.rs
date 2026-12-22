// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One mailbox subscription per relay this user reads, kept alive.

use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use futures_util::StreamExt;
use tokio::time::{interval, sleep_until};

use super::connections::RelayState;
use super::push::Mail;
use super::wire::{ClientFrame, ServerFrame, PUSH_UNREGISTERED};
use super::{
    back_off, connect, heartbeat, host, next_frame, next_reply, ping, received, send, unexpected,
    Hub, LinkError, Socket, Update, HEALTHY, INITIAL_BACKOFF,
};
use crate::client::{ClientError, Disposition, Received};

/// How long a dropped relay must stay quiet before it is checked as empty.
/// The relay sends a subscriber its whole backlog at once.
const DRAIN_QUIET: Duration = Duration::from_secs(3);
/// The longest wait before asking again for an envelope the core cannot take.
const MAX_REDELIVERY_DELAY: Duration = Duration::from_secs(300);

/// Why a subscription ended without failing.
enum Ended {
    /// A dropped relay had nothing left and no contact still uses it.
    Drained,
    /// The relay still holds an envelope the core could not take.
    Unapplied,
}

impl Hub {
    pub(super) async fn supervise_mailbox(self, url: String) {
        let mut backoff = INITIAL_BACKOFF;
        let mut redelivery = INITIAL_BACKOFF;
        self.connections.set_relay(&url, RelayState::Connecting);
        loop {
            let started = Instant::now();
            let mut failed = true;
            match self.serve_mailbox(&url, redelivery).await {
                Ok(Ended::Drained) => {
                    self.connections.drop_relay(&url);
                    self.status(format!(
                        "stopped reading {}: nothing left there",
                        host(&url)
                    ));
                    return;
                }
                Ok(Ended::Unapplied) => {
                    failed = false;
                    redelivery = (redelivery * 2).min(MAX_REDELIVERY_DELAY);
                    self.status(format!(
                        "asking {} again for a message this device could not apply",
                        host(&url)
                    ));
                }
                Err(error) => {
                    redelivery = INITIAL_BACKOFF;
                    self.status(format!("{} offline: {error}", host(&url)));
                    self.connections.set_relay(&url, error.into());
                }
            }
            if !self.client.lock().unwrap().is_reading(&url) {
                self.connections.drop_relay(&url);
                return;
            }
            if !failed || started.elapsed() > HEALTHY {
                backoff = INITIAL_BACKOFF;
            }
            if failed {
                back_off(&mut backoff).await;
            }
        }
    }

    /// Serves one mailbox subscription until it fails, or, for a dropped
    /// relay, until it has nothing left that anyone can still add to. Once
    /// the core could not take an envelope, it keeps receiving the others for
    /// `redelivery` and then ends, so the next subscription gets it again.
    async fn serve_mailbox(&self, url: &str, redelivery: Duration) -> Result<Ended, LinkError> {
        let (mut socket, _) = connect(url, &self.tls).await?;
        let mailbox = self.client.lock().unwrap().mailbox_address();
        send(&mut socket, &ClientFrame::subscribe(&mailbox)).await?;
        let nonce = match next_frame(&mut socket).await? {
            ServerFrame::Challenge { nonce } => nonce,
            other => return Err(unexpected("challenge", other).into()),
        };
        let auth = {
            let client = self.client.lock().unwrap();
            let signature = client
                .sign_relay_challenge(&nonce)
                .map_err(|error| error.to_string())?;
            ClientFrame::auth(&client.public_identity(), &signature)
        };
        send(&mut socket, &auth).await?;
        match next_reply(&mut socket).await? {
            ServerFrame::Ok { .. } => {}
            other => return Err(unexpected("ok", other).into()),
        }
        let mut unregistering = self.sync_push(&mut socket, url).await?;
        self.connections.set_relay(url, RelayState::Online);
        self.status(format!("receiving on {}", host(url)));

        let mut heartbeat = heartbeat();
        let mut last_seen = Instant::now();
        let mut quiet = interval(DRAIN_QUIET);
        quiet.reset();
        let mut resubscribe: Option<tokio::time::Instant> = None;
        loop {
            let mail = tokio::select! {
                _ = heartbeat.tick() => {
                    ping(&mut socket, last_seen).await?;
                    None
                }
                _ = sleep_until(resubscribe.unwrap_or_else(tokio::time::Instant::now)),
                    if resubscribe.is_some() => return Ok(Ended::Unapplied),
                _ = quiet.tick(), if resubscribe.is_none() => {
                    if !self.client.lock().unwrap().may_leave(url) {
                        continue;
                    }
                    let mail = self
                        .take_back_push(&mut socket, url, &mut unregistering)
                        .await?;
                    if mail.is_none() {
                        let mut client = self.client.lock().unwrap();
                        client.relay_drained(url).map_err(|e| e.to_string())?;
                        return Ok(Ended::Drained);
                    }
                    mail
                }
                frame = socket.next() => match received(frame, &mut last_seen)? {
                    Some(ServerFrame::Envelope { id, ciphertext }) => {
                        Some(Mail { id, ciphertext })
                    }
                    Some(ServerFrame::Signal { ciphertext }) => {
                        self.apply_signal(&ciphertext);
                        None
                    }
                    Some(ServerFrame::Ok { detail: Some(detail) })
                        if detail == PUSH_UNREGISTERED =>
                    {
                        self.push_removed(url, &mut unregistering)?;
                        None
                    }
                    _ => None,
                },
            };
            if let Some(Mail { id, ciphertext }) = mail {
                let disposition = self.consume(&mut socket, &id, &ciphertext).await?;
                if disposition == Disposition::Retry {
                    resubscribe.get_or_insert_with(|| tokio::time::Instant::now() + redelivery);
                }
                quiet.reset();
            }
        }
    }

    async fn consume(
        &self,
        socket: &mut Socket,
        id: &str,
        ciphertext: &str,
    ) -> Result<Disposition, String> {
        let disposition = match B64.decode(ciphertext) {
            Ok(frame) => {
                let received = self.client.lock().unwrap().receive(&frame);
                if let Received::Refused(error @ ClientError::RequestsFull) = &received {
                    self.status(error.to_string());
                }
                received.disposition()
            }
            Err(_) => Disposition::Consumed,
        };
        // Delete the relay copy only once the core has made it durable.
        if disposition == Disposition::Consumed {
            send(socket, &ClientFrame::Ack { id }).await?;
            self.updates.send(Update::EventsReady);
        }
        self.kick(); // receipts and acknowledgements to send back
        Ok(disposition)
    }

    /// Applies a live frame. Whatever the core makes of it, there is no
    /// relay copy to keep or delete.
    pub(super) fn apply_signal(&self, ciphertext: &str) {
        let Ok(frame) = B64.decode(ciphertext) else {
            return;
        };
        if let Received::Refused(error @ ClientError::RequestsFull) =
            self.client.lock().unwrap().receive(&frame)
        {
            self.status(error.to_string());
        }
        self.updates.send(Update::EventsReady);
        self.kick();
    }
}
