// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moves a mailbox's envelopes from its relays into a [`Spool`] without the
//! vault: what an iOS notification service extension runs while the host app
//! is suspended.
//!
//! For each relay it answers the mailbox challenge with the root key, then
//! stores each envelope durably and only then acks it, so the relay deletes
//! its copy only once the device holds one. It never decrypts, never touches
//! a [`Client`](crate::client::Client), and stops acking at the first envelope
//! the spool refuses. A `signal` was never stored, so it is neither spooled
//! nor acked.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::StreamExt;
use futures_util::future::join_all;
use pigeon_core::SigningKeypair;
use rustls::ClientConfig;
use tokio::time::{Instant, timeout, timeout_at};

use super::wire::{ClientFrame, ServerFrame};
use super::{PushToken, connect, next_frame, next_reply, received, send, unexpected};
use crate::spool::Spool;
use crate::wake::WakeSettings;

/// The relay sends a subscriber its whole backlog at once, so this long with
/// nothing new means the mailbox is empty.
const QUIET: Duration = Duration::from_millis(1_500);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DrainReport {
    /// Envelopes stored in the spool and acked.
    pub spooled: u32,
    /// Relays that did not authenticate the mailbox before the deadline.
    pub unreachable: Vec<String>,
}

/// Drains every relay in `settings` at once until each is quiet or `deadline`
/// passes. The push token, if there is one, is registered on each advertised
/// relay once it authenticates the mailbox, which renews a registration the
/// relay lost.
pub async fn drain_to_spool(
    seed: &[u8; 32],
    settings: &WakeSettings,
    spool: &Spool,
    tls: Arc<ClientConfig>,
    deadline: Instant,
) -> DrainReport {
    let key = SigningKeypair::from_seed(seed);
    let spooled = AtomicU32::new(0);
    let token = settings.push_token.as_ref();
    let advertised = settings.relays.iter().map(|url| (url, token));
    let relays = advertised.chain(settings.draining.iter().map(|url| (url, None)));
    let drains = relays.map(|(url, push_token)| {
        let relay = Relay {
            url,
            key: &key,
            push_token,
            spool,
            tls: &tls,
            spooled: &spooled,
        };
        async move {
            let mut reached = false;
            let _ = timeout_at(deadline, relay.drain(&mut reached)).await;
            (!reached).then(|| url.clone())
        }
    });
    let unreachable = join_all(drains).await.into_iter().flatten().collect();
    DrainReport {
        spooled: spooled.into_inner(),
        unreachable,
    }
}

struct Relay<'a> {
    url: &'a str,
    key: &'a SigningKeypair,
    push_token: Option<&'a PushToken>,
    spool: &'a Spool,
    tls: &'a Arc<ClientConfig>,
    spooled: &'a AtomicU32,
}

impl Relay<'_> {
    async fn drain(&self, reached: &mut bool) -> Result<(), String> {
        let (mut socket, _) = connect(self.url, self.tls).await?;
        let public = self.key.public_key();
        let mailbox = pigeon_core::mailbox_address(&public);
        send(&mut socket, &ClientFrame::subscribe(&mailbox)).await?;
        let nonce = match next_frame(&mut socket).await? {
            ServerFrame::Challenge { nonce } => nonce,
            other => return Err(unexpected("challenge", other)),
        };
        let signature = self.key.sign_mailbox_challenge(&nonce);
        send(&mut socket, &ClientFrame::auth(&public, &signature)).await?;
        match next_reply(&mut socket).await? {
            ServerFrame::Ok { .. } => {}
            other => return Err(unexpected("ok", other)),
        }
        *reached = true;
        if let Some(token) = self.push_token {
            let token = token.as_str();
            send(&mut socket, &ClientFrame::RegisterPush { token }).await?;
        }

        let mut last_seen = std::time::Instant::now();
        while let Ok(frame) = timeout(QUIET, socket.next()).await {
            let Some(ServerFrame::Envelope { id, ciphertext }) = received(frame, &mut last_seen)?
            else {
                continue;
            };
            let Ok(envelope) = B64.decode(ciphertext) else {
                continue;
            };
            if self.spool.store(&envelope).is_err() {
                return Ok(());
            }
            send(&mut socket, &ClientFrame::Ack { id: &id }).await?;
            self.spooled.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}
