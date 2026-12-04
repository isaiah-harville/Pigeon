// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Starting the relay hub and waiting for queued deposits to land.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

use pigeon_client::engine::Engine;
use pigeon_client::relay::{Event, Hub};

pub fn start_session(engine: &Arc<Mutex<Engine>>) -> (Hub, mpsc::UnboundedReceiver<Event>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (Hub::new(engine.clone(), tx), rx)
}

pub fn start_hub(engine: &Arc<Mutex<Engine>>, receive: bool) -> Hub {
    let (hub, mut events) = start_session(engine);
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let Event::Status(status) = event {
                eprintln!("  · {status}");
            }
        }
    });
    hub.start(receive);
    hub
}

/// Waits (bounded) until every queued deposit has a relay receipt.
pub async fn flush_outbox(hub: &Hub) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while hub.pending_count() > 0 {
        if tokio::time::Instant::now() > deadline {
            eprintln!(
                "Still queued after 30s; it stays sealed in your vault and goes out next time Pigeon runs."
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("Delivered to the relay.");
}
