// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Fetches the Welcome drops the core asks for, before this device is a
//! member of their group (ADR 0005), ported from the app's
//! `GroupWelcomeFetcher`. Knowing the locator is the only authorization, so
//! each fetch uses its own short-lived socket and never authenticates. The
//! core joins only if the bytes match the hash its locator notice names.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::task::JoinHandle;

use super::plan::endpoint;
use super::session::{handshake_frame, hello, send, unexpected};
use super::wire::{self, ClientFrame, ServerFrame};
use super::Shared;
use crate::relay::{back_off, host, open, Update, INITIAL_BACKOFF};
use crate::route::Action;

/// A Welcome drop the core asks this device to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fetch {
    pub item_id: String,
    pub relay_url: String,
    /// `wss://<host>/group/ws` on the relay.
    pub endpoint: String,
    pub locator: [u8; 32],
}

impl Fetch {
    /// The fetch for a routed item, or `None` for any other action or a
    /// relay URL with no group endpoint.
    pub(crate) fn of(item_id: String, action: &Action) -> Option<Self> {
        let Action::WelcomeFetch { relay_url, locator } = action else {
            return None;
        };
        Some(Self {
            item_id,
            endpoint: endpoint(relay_url)?,
            relay_url: relay_url.clone(),
            locator: *locator,
        })
    }
}

/// How the core settled a fetch's result.
#[derive(Debug)]
pub(crate) enum Settled {
    Joined,
    /// The relay no longer has the drop: the fetch is over.
    Missing,
    /// The core refused the bytes, such as a drop whose hash does not match
    /// the notice: the fetch is over.
    Refused(String),
    /// A local failure that may clear: fetch again later.
    Retry(String),
}

/// One task per pending fetch.
#[derive(Clone)]
pub(super) struct WelcomeFetches {
    shared: Shared,
    running: Arc<Mutex<HashMap<String, JoinHandle<()>>>>,
}

impl WelcomeFetches {
    pub(super) fn new(shared: Shared) -> Self {
        Self {
            shared,
            running: Arc::default(),
        }
    }

    /// Starts a task for each wanted fetch without one, and stops tasks for
    /// fetches the core no longer holds.
    pub(super) fn reconcile(&self, wanted: Vec<Fetch>) {
        let mut running = self.running.lock().unwrap();
        running.retain(|id, task| {
            let keep = !task.is_finished() && wanted.iter().any(|fetch| &fetch.item_id == id);
            if !keep {
                task.abort();
            }
            keep
        });
        for fetch in wanted {
            if !running.contains_key(&fetch.item_id) {
                let id = fetch.item_id.clone();
                running.insert(id, tokio::spawn(run(fetch, self.shared.clone())));
            }
        }
    }
}

async fn run(fetch: Fetch, shared: Shared) {
    let relay = host(&fetch.relay_url).to_owned();
    let mut backoff = INITIAL_BACKOFF;
    loop {
        match fetch_once(&fetch, &shared).await {
            Ok(welcome) => {
                let settled = shared
                    .client
                    .lock()
                    .unwrap()
                    .settle_welcome_fetch(&fetch.item_id, welcome);
                match settled {
                    Settled::Joined => {
                        let _ = shared.updates.send(Update::EventsReady);
                    }
                    Settled::Missing => shared.status(format!(
                        "group relay {relay} no longer has a group invitation for this device; ask to be added again"
                    )),
                    Settled::Refused(error) => shared.status(format!(
                        "refused a group invitation from group relay {relay}: {error}"
                    )),
                    Settled::Retry(error) => {
                        shared.status(format!(
                            "could not join a group from relay {relay} yet: {error}"
                        ));
                        back_off(&mut backoff).await;
                        continue;
                    }
                }
                shared.core_changed();
                return;
            }
            Err(error) => shared.status(format!("group relay {relay} offline: {error}")),
        }
        back_off(&mut backoff).await;
    }
}

/// The drop's bytes, or `None` when the relay no longer has it.
async fn fetch_once(fetch: &Fetch, shared: &Shared) -> Result<Option<Vec<u8>>, String> {
    let mut socket = open(&fetch.endpoint, &shared.tls, wire::MAX_FRAME_BYTES).await?;
    hello(&mut socket).await?;
    send(&mut socket, &ClientFrame::fetch_welcome(&fetch.locator)).await?;
    let result = match handshake_frame(&mut socket).await? {
        ServerFrame::WelcomeDrop { locator, welcome } if locator == fetch.locator => {
            Ok(Some(welcome))
        }
        ServerFrame::WelcomeMissing { locator } if locator == fetch.locator => Ok(None),
        other => Err(unexpected("welcome_drop", &other)),
    };
    let _ = socket.close(None).await;
    result
}
