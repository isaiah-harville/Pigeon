// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Relay transport for the terminal client, speaking the same mailbox
//! protocol as the iOS app (see [`wire`]).
//!
//! * **Receiving:** one authenticated subscription per relay we advertise,
//!   and per relay we dropped that may still hold mail. A dropped relay is
//!   read until a quiet spell finds nothing there and the client says no
//!   contact can still deposit on it ([`Client::relay_drained`]).
//!   The mailbox address is a digest of the ML-DSA-65 root key; the relay
//!   challenges us to present that key and sign its nonce under the mailbox
//!   challenge domain. An envelope is acked only after the core has durably
//!   applied it (or found it permanently unusable). The relay sends an
//!   envelope once per subscription, so one the core could not take yet makes
//!   the hub subscribe again after a growing delay.
//! * **Sending:** one publish-only connection per recipient relay, never the
//!   authenticated subscription, so a relay cannot tie a deposit to our
//!   mailbox. Deposits carry a digest of what they deposit as `request_id`
//!   ([`route::relay_request_id`]), so each `published` receipt retires the
//!   item it names. A connection publishes each item once, and again only if
//!   the relay refused it; a relay that stops confirming is reconnected, which
//!   publishes what is still pending (the recipient's core deduplicates).
//!   A contact's preferred relay goes first, and their other relays only when
//!   it does not take an item ([`preferred`]).
//!   Copies for this user's own devices leave later, on a connection of their
//!   own ([`apart`]). A connection closes once nothing is left to send ([`publish`]).
//!   A publisher watches the pending set, so an outage piles nothing up. A
//!   quiet item is
//!   published quietly to a protocol 6 relay and as an ordinary entry to an
//!   older one. A live item goes out once, as a `live` publish on a protocol
//!   6 connection open when it is dispatched, and is retired either way, so a
//!   typing indicator never arrives late ([`route::relay_delivery`]).
//! * **Signals:** a `signal` on a subscription is applied like an envelope,
//!   and never acknowledged: the relay kept no copy.
//!
//! Every socket runs a heartbeat and an idle deadline, so a half-open
//! connection is detected and replaced instead of silently swallowing traffic.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::ClientConfig;
use tokio::sync::Notify;

use crate::client::Client;
use crate::group_relay::GroupRelays;
use crate::invite::InviteRelays;
use crate::tasks::Tasks;

mod apart;
#[cfg(test)]
mod certificate_tests;
mod connections;
#[cfg(test)]
mod delivery_tests;
mod drain;
#[cfg(test)]
mod drain_tests;
#[cfg(feature = "history")]
pub(crate) mod handover;
mod mailbox;
mod preferred;
mod probe;
mod publish;
#[cfg(test)]
mod publish_tests;
mod published;
mod push;
mod socket;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod test_relay;
mod updates;
pub mod wire;
#[cfg(test)]
mod wire_corpus_live_tests;
#[cfg(test)]
mod wire_corpus_tests;

use apart::Lane;
pub(crate) use connections::Connections;
pub use connections::{GroupRelayState, RelayState};
pub use drain::{drain_to_spool, DrainReport};
pub use probe::{probe, Probe};
use publish::Publisher;
pub use push::PushToken;
pub(crate) use socket::{
    back_off, connect, heartbeat, next_frame, next_reply, open, ping, received, send, unexpected,
};
pub use socket::{host, LinkError};
pub use updates::{Listener, Update, Updates};

pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(20);
const IDLE_LIMIT: Duration = Duration::from_secs(60);
pub(crate) const OUTBOX_SWEEP: Duration = Duration::from_secs(10);
pub(crate) const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// A connection healthy this long reconnects promptly after it fails.
const HEALTHY: Duration = Duration::from_secs(60);

pub(crate) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The relay connections of one client. A hub runs once: after
/// [`Hub::stop`], make another to connect again.
#[derive(Clone)]
pub struct Hub {
    client: Arc<Mutex<Client>>,
    updates: Updates,
    tasks: Tasks,
    outbox_changed: Arc<Notify>,
    #[cfg(feature = "history")]
    handover_changed: Arc<Notify>,
    publishers: Arc<Mutex<HashMap<Lane, Publisher>>>,
    /// The protocol of each publish connection that is open now.
    publishing: Arc<Mutex<HashMap<Lane, u32>>>,
    /// Relays whose last publish connection failed. One that closed with
    /// nothing left to send did not.
    failing: Arc<Mutex<HashSet<String>>>,
    connections: Connections,
    tls: Arc<ClientConfig>,
    groups: GroupRelays,
    invites: InviteRelays,
}

impl Hub {
    /// `tls` comes from [`tls::client_config`].
    pub fn new(client: Arc<Mutex<Client>>, updates: Updates, tls: Arc<ClientConfig>) -> Self {
        let tasks = Tasks::default();
        let connections = Connections::new(updates.clone());
        let outbox_changed = Arc::new(Notify::new());
        let groups = GroupRelays::new(
            client.clone(),
            updates.clone(),
            tls.clone(),
            outbox_changed.clone(),
            tasks.clone(),
            connections.clone(),
        );
        let core_changed = {
            let (outbox, groups) = (outbox_changed.clone(), groups.clone());
            Arc::new(move || {
                outbox.notify_one();
                groups.kick();
            })
        };
        let invites = InviteRelays::new(
            client.clone(),
            updates.clone(),
            tls.clone(),
            core_changed,
            tasks.clone(),
        );
        Self {
            client,
            updates,
            tasks,
            tls,
            outbox_changed,
            #[cfg(feature = "history")]
            handover_changed: Arc::default(),
            publishers: Arc::default(),
            publishing: Arc::default(),
            failing: Arc::default(),
            connections,
            groups,
            invites,
        }
    }

    /// Starts receiving on our own relays, each group's relay, and each
    /// invite inbox, and draining the outbox.
    pub fn start(&self, receive: bool) {
        self.invites.start(receive);
        if receive {
            self.groups.start();
            let relays = self.client.lock().unwrap().reading_relays();
            for url in relays {
                let hub = self.clone();
                self.tasks
                    .spawn(async move { hub.supervise_mailbox(url).await });
            }
        }
        #[cfg(feature = "history")]
        {
            let hub = self.clone();
            self.tasks.spawn(async move { hub.run_handover().await });
        }
        let hub = self.clone();
        self.tasks.spawn(async move { hub.run_outbox().await });
    }

    /// Ends every relay connection and waits until each has let go of the
    /// client. What was queued stays pending in the core for the next hub.
    pub async fn stop(&self) {
        self.tasks.stop().await;
        self.connections.clear();
    }

    /// Wakes the outbox, the group relay connections, and the invite inboxes
    /// after a local command changed what the core wants delivered.
    pub fn kick(&self) {
        self.outbox_changed.notify_one();
        #[cfg(feature = "history")]
        self.handover_changed.notify_one();
        self.groups.kick();
        self.invites.kick();
    }

    pub fn online_relays(&self) -> Vec<String> {
        self.relay_states()
            .into_iter()
            .filter(|(_, state)| *state == RelayState::Online)
            .map(|(url, _)| url)
            .collect()
    }

    /// The state of each relay this hub reads, by URL. Empty once stopped.
    pub fn relay_states(&self) -> BTreeMap<String, RelayState> {
        self.connections.relays()
    }

    /// The state of each group's relay connection, by group id in hex.
    pub fn group_relay_states(&self) -> HashMap<String, GroupRelayState> {
        self.connections.groups()
    }

    pub fn pending_count(&self) -> usize {
        self.client
            .lock()
            .unwrap()
            .pending_deposits()
            .map_or(0, |deposits| deposits.len())
    }

    fn status(&self, message: impl Into<String>) {
        self.updates.send(Update::Status(message.into()));
    }
}
