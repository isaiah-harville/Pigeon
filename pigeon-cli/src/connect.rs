// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Starting the relay hub and waiting for queued deposits to land.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pigeon_client::client::Client;
use pigeon_client::relay::{Hub, Listener, Update, Updates};
use pigeon_client::tls::ClientConfig;

use crate::Result;

pub fn start_session(client: &Arc<Mutex<Client>>, tls: &Arc<ClientConfig>) -> (Hub, Listener) {
    let updates = Updates::default();
    let listener = updates.listen();
    (Hub::new(client.clone(), updates, tls.clone()), listener)
}

/// Starts a hub whose status lines go to stderr. Its events stay pending in
/// the client for the caller to drain into history.
pub fn start_hub(client: &Arc<Mutex<Client>>, tls: &Arc<ClientConfig>, receive: bool) -> Hub {
    let (hub, updates) = start_session(client, tls);
    tokio::spawn(async move {
        while let Some(update) = updates.next().await {
            if let Update::Status(status) = update {
                eprintln!("  · {status}");
            }
        }
    });
    hub.start(receive);
    hub
}

/// Waits (bounded) until every queued deposit has a relay receipt, and fails
/// if any is still queued at the deadline.
pub async fn flush_outbox(hub: &Hub) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while hub.pending_count() > 0 {
        if tokio::time::Instant::now() > deadline {
            return Err(
                "still queued after 30s; it stays sealed in your vault and goes out next time Pigeon runs"
                    .into(),
            );
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("Delivered to the relay.");
    Ok(())
}
