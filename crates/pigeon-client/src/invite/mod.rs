// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Invite inboxes over the mailbox protocol (`/ws`), ported from the app's
//! `GroupInviteRelayTransport`. The core holds every inbox key, seals and
//! opens every envelope, and keeps the outbound queue; this module only
//! carries ciphertext.
//!
//! * **Reading:** one connection per inbox the core still needs: each live
//!   invite this device made, and the reply inbox of each join that waits
//!   for an answer or a Welcome. `invite_subscribe`, then the relay's
//!   challenge is signed with the inbox key inside the core. An envelope is
//!   acked once the core has applied or durably rejected it.
//! * **Publishing:** one connection per relay, one envelope at a time; the
//!   core forgets an envelope only after the relay's `published` receipt.
//!   Invite publishes need no admission work; the relay limits them per
//!   address instead, and refuses with an error that this connection backs
//!   off from.

mod session;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pigeon_core::SigningPublicKey;
use rustls::ClientConfig;
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio::time::timeout;

use crate::client::Client;
use crate::group_relay::plan::tls_endpoint;
use crate::relay::{OUTBOX_SWEEP, Update, Updates};
use crate::tasks::Tasks;

/// An invite or reply inbox on a relay.
#[derive(Clone, Debug)]
pub(crate) struct Inbox {
    pub relay_url: String,
    /// `wss://<host>/ws` on the relay.
    pub endpoint: String,
    pub key: SigningPublicKey,
    pub address: [u8; 32],
}

impl Inbox {
    /// `None` for a relay URL with no TLS endpoint.
    pub(crate) fn new(relay_url: &str, key: SigningPublicKey) -> Option<Self> {
        Some(Self {
            relay_url: relay_url.to_owned(),
            endpoint: endpoint(relay_url)?,
            address: pigeon_core::mailbox_address(&key),
            key,
        })
    }

    fn id(&self) -> InboxId {
        (self.endpoint.clone(), self.address)
    }
}

/// An inbox's endpoint and mailbox address.
type InboxId = (String, [u8; 32]);

/// A sealed envelope the core wants stored in an inbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Publish {
    pub item_id: String,
    pub relay_url: String,
    pub endpoint: String,
    pub address: [u8; 32],
    /// Base64, as the relay stores it.
    pub ciphertext: String,
}

impl Publish {
    pub(crate) fn new(
        item_id: String,
        relay_url: &str,
        address: [u8; 32],
        ciphertext: String,
    ) -> Option<Self> {
        Some(Self {
            item_id,
            relay_url: relay_url.to_owned(),
            endpoint: endpoint(relay_url)?,
            address,
            ciphertext,
        })
    }
}

/// What the core wants from the invite relays right now.
pub(crate) struct Work {
    pub inboxes: Vec<Inbox>,
    pub publishes: Vec<Publish>,
}

/// The mailbox endpoint on an invite's relay.
fn endpoint(relay_url: &str) -> Option<String> {
    tls_endpoint(relay_url, "/ws")
}

/// What an invite session needs from outside it.
#[derive(Clone)]
struct Shared {
    client: Arc<Mutex<Client>>,
    updates: Updates,
    tasks: Tasks,
    tls: Arc<ClientConfig>,
    /// Wakes the hub's outbox and group relays after the core changed.
    core_changed: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn status(&self, message: String) {
        self.updates.send(Update::Status(message));
    }
}

#[derive(Clone)]
pub(crate) struct InviteRelays {
    shared: Shared,
    changed: Arc<Notify>,
    readers: Arc<Mutex<HashMap<InboxId, AbortHandle>>>,
    publishers: Arc<Mutex<HashMap<String, Publisher>>>,
}

struct Publisher {
    queue: watch::Sender<Vec<Publish>>,
    task: AbortHandle,
}

impl InviteRelays {
    pub(crate) fn new(
        client: Arc<Mutex<Client>>,
        updates: Updates,
        tls: Arc<ClientConfig>,
        core_changed: Arc<dyn Fn() + Send + Sync>,
        tasks: Tasks,
    ) -> Self {
        Self {
            shared: Shared {
                client,
                updates,
                tasks,
                tls,
                core_changed,
            },
            changed: Arc::new(Notify::new()),
            readers: Arc::default(),
            publishers: Arc::default(),
        }
    }

    /// Reconciles connections with the core now and after every
    /// [`InviteRelays::kick`]. Inboxes are read only when `receive` is set.
    pub(crate) fn start(&self, receive: bool) {
        let relays = self.clone();
        self.shared.tasks.spawn(async move {
            loop {
                relays.reconcile(receive);
                let _ = timeout(OUTBOX_SWEEP, relays.changed.notified()).await;
            }
        });
    }

    pub(crate) fn kick(&self) {
        self.changed.notify_one();
    }

    fn reconcile(&self, receive: bool) {
        let work = match self.shared.client.lock().unwrap().invite_work() {
            Ok(work) => work,
            Err(error) => {
                self.shared
                    .status(format!("invite links unavailable: {error}"));
                return;
            }
        };
        if receive {
            self.reconcile_readers(work.inboxes);
        }
        self.reconcile_publishers(work.publishes);
    }

    fn reconcile_readers(&self, inboxes: Vec<Inbox>) {
        let mut readers = self.readers.lock().unwrap();
        readers.retain(|id, task| {
            let keep = !task.is_finished() && inboxes.iter().any(|inbox| inbox.id() == *id);
            if !keep {
                task.abort();
            }
            keep
        });
        for inbox in inboxes {
            if let std::collections::hash_map::Entry::Vacant(entry) = readers.entry(inbox.id()) {
                entry.insert(
                    self.shared
                        .tasks
                        .spawn(session::read(inbox, self.relay_shared())),
                );
            }
        }
    }

    fn reconcile_publishers(&self, publishes: Vec<Publish>) {
        let mut by_endpoint: HashMap<String, Vec<Publish>> = HashMap::new();
        for publish in publishes {
            by_endpoint
                .entry(publish.endpoint.clone())
                .or_default()
                .push(publish);
        }
        let mut publishers = self.publishers.lock().unwrap();
        publishers.retain(|endpoint, publisher| {
            let keep = !publisher.task.is_finished() && by_endpoint.contains_key(endpoint);
            if !keep {
                publisher.task.abort();
            }
            keep
        });
        for (endpoint, queue) in by_endpoint {
            match publishers.get(&endpoint) {
                Some(publisher) => {
                    publisher.queue.send_if_modified(|current| {
                        let modified = *current != queue;
                        *current = queue;
                        modified
                    });
                }
                None => {
                    let (sender, receiver) = watch::channel(queue);
                    let task = self.shared.tasks.spawn(session::publish(
                        endpoint.clone(),
                        receiver,
                        self.relay_shared(),
                    ));
                    publishers.insert(
                        endpoint,
                        Publisher {
                            queue: sender,
                            task,
                        },
                    );
                }
            }
        }
    }

    /// The shared state, with a core change also waking this reconcile loop.
    fn relay_shared(&self) -> Shared {
        let changed = self.changed.clone();
        let outer = self.shared.core_changed.clone();
        Shared {
            core_changed: Arc::new(move || {
                changed.notify_one();
                outer();
            }),
            ..self.shared.clone()
        }
    }
}
