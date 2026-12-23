// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group relay connections (protocol 9 on `/group/ws`), ported from the app's
//! `GroupRelayTransport`. Every cryptographic step stays in `pigeon-core`.
//!
//! * **Which connections:** after every core change, [`plan::plan`] decides
//!   from the snapshot which connections should exist and what each delivers.
//!   A group gets one connection per coordination id while it is active or has
//!   pending relay items. A registration for a new coordination id signed over
//!   one of this device's capability keys opens the connection that moves the
//!   group there.
//! * **One session:** hello; a queued registration first, with proof-of-work
//!   admission when the relay asks ([`admission`]); then the capability
//!   challenge, signed by the core; then one request at a time.
//! * **Delivery:** an item is acknowledged to the core only after the relay
//!   stored it. Entries are applied to the core one by one, and the relay
//!   cursor advances past them only after all of them were applied, so a crash
//!   or failure fetches them again from the relay's cursor.
//!
//! * **Order:** commit candidates go to the relay coordinator, and its
//!   signed receipts, for this device's submissions and fetched for everyone
//!   else's, go to the core, which verifies them ([`coordinator`]).
//! * **Welcome drops (ADR 0005):** an admin deposits a Welcome on its
//!   group's authenticated connection; a new member fetches it by locator on
//!   a short-lived unauthenticated socket ([`welcome`]).

mod admission;
mod connection;
mod coordinator;
mod operation;
pub(crate) mod plan;
mod session;
#[cfg(test)]
mod tests;
mod welcome;
pub mod wire;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::ClientConfig;
use tokio::sync::{mpsc, Notify};
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::client::Client;
use crate::relay::{Connections, GroupRelayState, Update, Updates, OUTBOX_SWEEP};
use crate::tasks::Tasks;
use connection::Connection;
pub use coordinator::coordinator_key;
use plan::{Effect, Target};
use welcome::WelcomeFetches;
pub(crate) use welcome::{Fetch, Settled};

/// What a reconcile sends a running connection: the group's target when the
/// connection was kept, and every effect the core holds for it.
struct Reconciled {
    target: Option<Target>,
    effects: Vec<Effect>,
}

struct Handle {
    target: Target,
    syncs: mpsc::UnboundedSender<Reconciled>,
    task: AbortHandle,
}

/// What a connection's session needs from outside it.
#[derive(Clone)]
struct Shared {
    client: Arc<Mutex<Client>>,
    updates: Updates,
    tasks: Tasks,
    tls: Arc<ClientConfig>,
    /// Wakes the reconcile loop after a session changed the core.
    changed: Arc<Notify>,
    /// Wakes the 1:1 outbox, which may have new items after a group change.
    outbox: Arc<Notify>,
    states: Connections,
}

impl Shared {
    /// Wakes the reconcile loop, the 1:1 outbox, and the host. Any core
    /// change can release events, such as a group change the core held
    /// until the relay accepted this device's new capability.
    fn core_changed(&self) {
        self.changed.notify_one();
        self.outbox.notify_one();
        self.updates.send(Update::EventsReady);
    }

    /// Tells the host how the group's connection does. One to a mailbox the group
    /// left says nothing about the group.
    fn show(&self, target: &Target, state: GroupRelayState) {
        if !target.is_former {
            self.states
                .set_group(target.coordination_id, target.group_id, state);
        }
    }

    fn status(&self, message: String) {
        self.updates.send(Update::Status(message));
    }
}

#[derive(Clone)]
pub(crate) struct GroupRelays {
    shared: Shared,
    connections: Arc<Mutex<HashMap<[u8; 32], Handle>>>,
    welcomes: WelcomeFetches,
}

impl GroupRelays {
    pub(crate) fn new(
        client: Arc<Mutex<Client>>,
        updates: Updates,
        tls: Arc<ClientConfig>,
        outbox: Arc<Notify>,
        tasks: Tasks,
        states: Connections,
    ) -> Self {
        let shared = Shared {
            client,
            updates,
            tasks,
            tls,
            changed: Arc::new(Notify::new()),
            outbox,
            states,
        };
        Self {
            welcomes: WelcomeFetches::new(shared.clone()),
            shared,
            connections: Arc::default(),
        }
    }

    /// Starts reconciling connections with the core, now and after every
    /// [`GroupRelays::kick`].
    pub(crate) fn start(&self) {
        let relays = self.clone();
        self.shared.tasks.spawn(async move {
            loop {
                let wait = relays.send_receipts().min(relays.sync_devices());
                relays.reconcile();
                let _ = timeout(wait, relays.shared.changed.notified()).await;
            }
        });
    }

    pub(crate) fn kick(&self) {
        self.shared.changed.notify_one();
    }

    /// Queues the group receipts that are due, and returns how long the loop
    /// may wait for the next ones.
    fn send_receipts(&self) -> Duration {
        let mut client = self.shared.client.lock().unwrap();
        if let Err(error) = client.send_due_group_receipts(Instant::now()) {
            self.shared
                .status(format!("group delivery receipts wait: {error}"));
        }
        client.next_group_receipts().map_or(OUTBOX_SWEEP, |due| {
            due.saturating_duration_since(Instant::now())
                .min(OUTBOX_SWEEP)
        })
    }

    /// Keeps each person's devices in step with their list, and returns how long
    /// the loop may wait before the next step.
    fn sync_devices(&self) -> Duration {
        let synced = self
            .shared
            .client
            .lock()
            .unwrap()
            .sync_group_devices(Instant::now());
        match synced {
            Ok(synced) => {
                if let Some(error) = synced.failed {
                    self.shared
                        .status(format!("a person's devices in a group wait: {error}"));
                }
                if synced.took_step {
                    self.shared.outbox.notify_one();
                    self.shared.updates.send(Update::EventsReady);
                }
                synced.next.map_or(OUTBOX_SWEEP, |next| {
                    next.saturating_duration_since(Instant::now())
                        .min(OUTBOX_SWEEP)
                })
            }
            Err(error) => {
                self.shared
                    .status(format!("a person's devices in a group wait: {error}"));
                OUTBOX_SWEEP
            }
        }
    }

    fn reconcile(&self) {
        let (view, fetches) = match self.shared.client.lock().unwrap().group_relay_work() {
            Ok(work) => work,
            Err(error) => {
                self.shared
                    .status(format!("group relays unavailable: {error}"));
                return;
            }
        };
        self.welcomes.reconcile(fetches);
        let mut connections = self.connections.lock().unwrap();
        let open: HashMap<_, _> = connections
            .iter()
            .map(|(id, handle)| (*id, handle.target.clone()))
            .collect();
        let plan = plan::plan(&view, &open);
        for id in &plan.close {
            if let Some(handle) = connections.remove(id) {
                handle.task.abort();
            }
        }
        let mut kept = HashMap::new();
        for target in plan.keep {
            if let Some(handle) = connections.get_mut(&target.coordination_id) {
                handle.target = target.clone();
            }
            kept.insert(target.coordination_id, target);
        }
        for opening in plan.open {
            let (syncs, receiver) = mpsc::unbounded_channel();
            let id = opening.target.coordination_id;
            let connection =
                Connection::new(opening.target.clone(), opening.confirms_authorization);
            let task = self.shared.tasks.spawn(session::supervise(
                connection,
                receiver,
                self.shared.clone(),
            ));
            connections.insert(
                id,
                Handle {
                    target: opening.target,
                    syncs,
                    task,
                },
            );
        }
        // Also what a connection reported while it was being stopped.
        self.shared.states.retain_groups(|id| {
            connections
                .get(id)
                .is_some_and(|open| !open.target.is_former)
        });
        for (id, effects) in plan.effects {
            if let Some(handle) = connections.get(&id) {
                let _ = handle.syncs.send(Reconciled {
                    target: kept.remove(&id),
                    effects,
                });
            }
        }
    }
}
