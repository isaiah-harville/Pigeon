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
//!   applied it (or found it permanently unusable).
//! * **Sending:** one publish-only connection per recipient relay. Deposits
//!   carry the core outbound item id as `request_id`, so each `published`
//!   receipt retires exactly one item; anything unconfirmed is re-sent after a
//!   timeout or reconnect (the recipient's core deduplicates). A quiet item is
//!   published quietly to a protocol 6 relay and as an ordinary entry to an
//!   older one. A live item goes out once, as a `live` publish on a protocol
//!   6 connection open when it is dispatched, and is retired either way, so a
//!   typing indicator never arrives late ([`route::relay_delivery`]).
//! * **Signals:** a `signal` on a subscription is applied like an envelope,
//!   and never acknowledged: the relay kept no copy.
//!
//! Every socket runs a heartbeat and an idle deadline, so a half-open
//! connection is detected and replaced instead of silently swallowing traffic.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use futures_util::StreamExt;
use rustls::ClientConfig;
use tokio::sync::{mpsc, Notify};
use tokio::time::{interval, timeout};

use crate::client::{Client, ClientError, Deposit, Disposition, Received};
use crate::group_relay::GroupRelays;
use crate::invite::InviteRelays;
use crate::route::{self, RelayDelivery, RelayLink};

mod socket;
pub mod wire;
#[cfg(test)]
mod wire_corpus_live_tests;
#[cfg(test)]
mod wire_corpus_tests;

pub use socket::host;
pub(crate) use socket::{
    back_off, connect, heartbeat, next_frame, next_reply, open, ping, received, send, unexpected,
};
use wire::{ClientFrame, Delivery, ServerFrame};

pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(20);
const IDLE_LIMIT: Duration = Duration::from_secs(60);
const RESEND_AFTER: Duration = Duration::from_secs(30);
pub(crate) const OUTBOX_SWEEP: Duration = Duration::from_secs(10);
pub(crate) const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// How long a dropped relay must stay quiet before it is checked as empty.
/// The relay sends a subscriber its whole backlog at once.
const DRAIN_QUIET: Duration = Duration::from_secs(3);

/// What the hub reports to its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The client may have events for the host: drain
    /// [`Client::next_event`] and acknowledge each one.
    EventsReady,
    /// A line about relay connectivity, for people.
    Status(String),
}

pub(crate) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[derive(Clone)]
pub struct Hub {
    client: Arc<Mutex<Client>>,
    updates: mpsc::UnboundedSender<Update>,
    outbox_changed: Arc<Notify>,
    in_flight: Arc<Mutex<HashMap<(String, String), Instant>>>,
    publishers: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Queued>>>>,
    /// The protocol of each publish connection that is open now.
    publishing: Arc<Mutex<HashMap<String, u32>>>,
    online: Arc<Mutex<HashSet<String>>>,
    tls: Arc<ClientConfig>,
    groups: GroupRelays,
    invites: InviteRelays,
}

impl Hub {
    /// `tls` comes from [`tls::client_config`].
    pub fn new(
        client: Arc<Mutex<Client>>,
        updates: mpsc::UnboundedSender<Update>,
        tls: Arc<ClientConfig>,
    ) -> Self {
        let outbox_changed = Arc::new(Notify::new());
        let groups = GroupRelays::new(
            client.clone(),
            updates.clone(),
            tls.clone(),
            outbox_changed.clone(),
        );
        let core_changed = {
            let (outbox, groups) = (outbox_changed.clone(), groups.clone());
            Arc::new(move || {
                outbox.notify_one();
                groups.kick();
            })
        };
        let invites = InviteRelays::new(client.clone(), updates.clone(), tls.clone(), core_changed);
        Self {
            client,
            updates,
            tls,
            outbox_changed,
            in_flight: Arc::default(),
            publishers: Arc::default(),
            publishing: Arc::default(),
            online: Arc::default(),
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
                tokio::spawn(async move { hub.supervise_mailbox(url).await });
            }
        }
        let hub = self.clone();
        tokio::spawn(async move { hub.run_outbox().await });
    }

    /// Wakes the outbox, the group relay connections, and the invite inboxes
    /// after a local command changed what the core wants delivered.
    pub fn kick(&self) {
        self.outbox_changed.notify_one();
        self.groups.kick();
        self.invites.kick();
    }

    pub fn online_relays(&self) -> Vec<String> {
        let mut relays: Vec<_> = self.online.lock().unwrap().iter().cloned().collect();
        relays.sort();
        relays
    }

    pub fn pending_count(&self) -> usize {
        self.client
            .lock()
            .unwrap()
            .pending_deposits()
            .map_or(0, |deposits| deposits.len())
    }

    fn status(&self, message: impl Into<String>) {
        let _ = self.updates.send(Update::Status(message.into()));
    }

    // MARK: - Receiving

    async fn supervise_mailbox(self, url: String) {
        let mut backoff = INITIAL_BACKOFF;
        loop {
            let started = Instant::now();
            match self.serve_mailbox(&url).await {
                Ok(Drained) => {
                    self.online.lock().unwrap().remove(&url);
                    self.status(format!(
                        "stopped reading {}: nothing left there",
                        host(&url)
                    ));
                    return;
                }
                Err(error) => self.status(format!("{} offline: {error}", host(&url))),
            }
            self.online.lock().unwrap().remove(&url);
            if !self.client.lock().unwrap().is_reading(&url) {
                return;
            }
            // A connection that was healthy for a while reconnects promptly.
            if started.elapsed() > Duration::from_secs(60) {
                backoff = INITIAL_BACKOFF;
            }
            back_off(&mut backoff).await;
        }
    }

    /// Serves one mailbox subscription until it fails, or, for a dropped
    /// relay, until it has nothing left that anyone can still add to.
    async fn serve_mailbox(&self, url: &str) -> Result<Drained, String> {
        let (mut socket, _) = connect(url, &self.tls).await?;
        let mailbox = self.client.lock().unwrap().mailbox_address();
        send(&mut socket, &ClientFrame::subscribe(&mailbox)).await?;
        let nonce = match next_frame(&mut socket).await? {
            ServerFrame::Challenge { nonce } => nonce,
            other => return Err(unexpected("challenge", other)),
        };
        let auth = {
            let client = self.client.lock().unwrap();
            ClientFrame::auth(
                &client.public_identity(),
                &client.sign_relay_challenge(&nonce),
            )
        };
        send(&mut socket, &auth).await?;
        match next_reply(&mut socket).await? {
            ServerFrame::Ok {} => {}
            other => return Err(unexpected("ok", other)),
        }
        self.online.lock().unwrap().insert(url.to_owned());
        self.status(format!("receiving on {}", host(url)));

        let mut heartbeat = heartbeat();
        let mut last_seen = Instant::now();
        let mut quiet = interval(DRAIN_QUIET);
        quiet.reset();
        loop {
            tokio::select! {
                _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
                _ = quiet.tick() => {
                    let mut client = self.client.lock().unwrap();
                    if client.is_draining(url)
                        && client.relay_drained(url).map_err(|e| e.to_string())?
                    {
                        return Ok(Drained);
                    }
                }
                frame = socket.next() => match received(frame, &mut last_seen)? {
                    Some(ServerFrame::Envelope { id, ciphertext }) => {
                        self.consume(&mut socket, &id, &ciphertext).await?;
                        quiet.reset();
                    }
                    Some(ServerFrame::Signal { ciphertext }) => self.apply_signal(&ciphertext),
                    _ => {}
                },
            }
        }
    }

    async fn consume(&self, socket: &mut Socket, id: &str, ciphertext: &str) -> Result<(), String> {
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
            let _ = self.updates.send(Update::EventsReady);
        }
        self.kick(); // receipts and acknowledgements to send back
        Ok(())
    }

    /// Applies a live frame. Whatever the core makes of it, there is no
    /// relay copy to keep or delete.
    fn apply_signal(&self, ciphertext: &str) {
        let Ok(frame) = B64.decode(ciphertext) else {
            return;
        };
        if let Received::Refused(error @ ClientError::RequestsFull) =
            self.client.lock().unwrap().receive(&frame)
        {
            self.status(error.to_string());
        }
        let _ = self.updates.send(Update::EventsReady);
        self.kick();
    }

    // MARK: - Sending

    async fn run_outbox(self) {
        loop {
            self.dispatch_pending();
            // A group relay change, such as a Welcome deposit, can release an
            // invite envelope.
            self.invites.kick();
            let _ = timeout(OUTBOX_SWEEP, self.outbox_changed.notified()).await;
        }
    }

    fn dispatch_pending(&self) {
        let deposits = match self.client.lock().unwrap().pending_deposits() {
            Ok(deposits) => deposits,
            Err(error) => {
                self.status(format!("outbox unavailable: {error}"));
                return;
            }
        };
        let pending: HashSet<_> = deposits.iter().map(in_flight_key).collect();
        let mut in_flight = self.in_flight.lock().unwrap();
        in_flight.retain(|key, _| pending.contains(key));
        let mut spent = Vec::new();
        for deposit in deposits {
            let link = match self.publishing.lock().unwrap().get(&deposit.relay_url) {
                Some(protocol) => RelayLink::Open {
                    quiet_and_live: *protocol >= wire::PROTOCOL_VERSION,
                },
                None => RelayLink::Closed,
            };
            match route::relay_delivery(deposit.delivery, link) {
                RelayDelivery::Retire => {
                    spent.push(deposit.item_id);
                    self.publisher(&deposit.relay_url);
                    continue;
                }
                RelayDelivery::Live => spent.push(deposit.item_id.clone()),
                RelayDelivery::Wait | RelayDelivery::Store | RelayDelivery::StoreQuietly => {
                    let key = in_flight_key(&deposit);
                    if in_flight
                        .get(&key)
                        .is_some_and(|sent| sent.elapsed() < RESEND_AFTER)
                    {
                        continue;
                    }
                    in_flight.insert(key, Instant::now());
                }
            }
            let sender = self.publisher(&deposit.relay_url);
            let _ = sender.send(Queued {
                deposit,
                at: Instant::now(),
            });
        }
        drop(in_flight);
        if !spent.is_empty() {
            let mut client = self.client.lock().unwrap();
            for item_id in spent {
                client.deposit_confirmed(&item_id);
            }
            let _ = self.updates.send(Update::EventsReady);
        }
    }

    fn publisher(&self, url: &str) -> mpsc::UnboundedSender<Queued> {
        let mut publishers = self.publishers.lock().unwrap();
        if let Some(existing) = publishers.get(url).filter(|tx| !tx.is_closed()) {
            return existing.clone();
        }
        let (tx, rx) = mpsc::unbounded_channel();
        publishers.insert(url.to_owned(), tx.clone());
        let hub = self.clone();
        let url = url.to_owned();
        tokio::spawn(async move { hub.supervise_publisher(url, rx).await });
        tx
    }

    async fn supervise_publisher(self, url: String, mut queue: mpsc::UnboundedReceiver<Queued>) {
        let mut backoff = INITIAL_BACKOFF;
        let mut held: Vec<Deposit> = Vec::new();
        loop {
            let served = self.serve_publisher(&url, &mut queue, &mut held).await;
            self.publishing.lock().unwrap().remove(&url);
            match served {
                Ok(()) => return,
                Err(error) => self.status(format!("cannot deliver via {}: {error}", host(&url))),
            }
            // Let the outbox re-dispatch anything this connection never confirmed.
            {
                let mut in_flight = self.in_flight.lock().unwrap();
                for deposit in held.drain(..) {
                    in_flight.remove(&in_flight_key(&deposit));
                }
            }
            back_off(&mut backoff).await;
            self.kick();
        }
    }

    async fn serve_publisher(
        &self,
        url: &str,
        queue: &mut mpsc::UnboundedReceiver<Queued>,
        held: &mut Vec<Deposit>,
    ) -> Result<(), String> {
        let (mut socket, protocol) = connect(url, &self.tls).await?;
        let opened = Instant::now();
        self.publishing
            .lock()
            .unwrap()
            .insert(url.to_owned(), protocol);
        let link = RelayLink::Open {
            quiet_and_live: protocol >= wire::PROTOCOL_VERSION,
        };
        let mut heartbeat = heartbeat();
        let mut last_seen = Instant::now();
        // Deposits queued while this connection was coming up.
        for deposit in held.iter() {
            publish(
                &mut socket,
                deposit,
                route::relay_delivery(deposit.delivery, link),
            )
            .await?;
        }
        loop {
            tokio::select! {
                _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
                next = queue.recv() => {
                    let Some(Queued { deposit, at }) = next else { return Ok(()) };
                    match route::relay_delivery(deposit.delivery, link) {
                        // Only on the connection that was open when it was
                        // dispatched; never held for another.
                        RelayDelivery::Live if at >= opened => {
                            publish(&mut socket, &deposit, RelayDelivery::Live).await?;
                        }
                        RelayDelivery::Live | RelayDelivery::Retire | RelayDelivery::Wait => {}
                        carried => {
                            // Held before the write, so a write that fails
                            // still hands the deposit back to the outbox at once.
                            held.push(deposit);
                            publish(&mut socket, &held[held.len() - 1], carried).await?;
                        }
                    }
                }
                frame = socket.next() => {
                    match received(frame, &mut last_seen)? {
                        Some(ServerFrame::Published { request_id: Some(id) }) => {
                            held.retain(|deposit| deposit.item_id != id);
                            self.client.lock().unwrap().deposit_confirmed(&id);
                            self.in_flight.lock().unwrap().remove(&(id, url.to_owned()));
                            let _ = self.updates.send(Update::EventsReady);
                            self.kick();
                        }
                        Some(ServerFrame::Error { message, request_id }) => {
                            self.status(format!("{} refused a message: {message}", host(url)));
                            // Leave it in flight; it is retried after RESEND_AFTER
                            // without blocking anything queued behind it.
                            if let Some(id) = request_id {
                                held.retain(|deposit| deposit.item_id != id);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

/// A dropped relay that had nothing left and that no contact still uses.
struct Drained;

/// A deposit handed to a relay's publisher, and when.
struct Queued {
    deposit: Deposit,
    at: Instant,
}

/// One deposit of an item on one relay.
fn in_flight_key(deposit: &Deposit) -> (String, String) {
    (deposit.item_id.clone(), deposit.relay_url.clone())
}

/// Publishes `deposit` as `carried` says: an ordinary entry, quietly, or live.
async fn publish(
    socket: &mut Socket,
    deposit: &Deposit,
    carried: RelayDelivery,
) -> Result<(), String> {
    let delivery = match carried {
        RelayDelivery::StoreQuietly => Some(Delivery::Quiet),
        RelayDelivery::Live => Some(Delivery::Live),
        RelayDelivery::Store => None,
        RelayDelivery::Wait | RelayDelivery::Retire => return Ok(()),
    };
    let frame = ClientFrame::Publish {
        recipient: hex::encode(deposit.recipient),
        ciphertext: &deposit.frame,
        request_id: &deposit.item_id,
        delivery,
    };
    send(socket, &frame).await
}
