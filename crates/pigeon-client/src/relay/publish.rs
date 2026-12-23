// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The outbox: one publish-only connection per recipient relay, and another for
//! copies to this user's own devices. Each watches the deposits still pending for its relay, so what it has to send is
//! bounded by the core's pending set however long the relay is away. A
//! connection shows the relay this user's address, so it ends once the relay
//! has stored everything, or [`LIVE_LINGER`] after the last live item.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::sync::{mpsc, watch};
use tokio::time::{interval, sleep_until, timeout};

use super::apart::{Apart, Lane};
use super::preferred::Waiting;
use super::published::Published;
use super::wire::{self, ClientFrame, Delivery, ServerFrame};
use super::{
    back_off, connect, heartbeat, host, ping, received, send, Hub, LinkError, Socket, Update,
    HEALTHY, INITIAL_BACKOFF, OUTBOX_SWEEP,
};
use crate::client::Deposit;
use crate::route::{self, RelayDelivery, RelayLink};

/// Live items waiting for a connection to send them. More are dropped: a
/// typing indicator is worth nothing late.
const MAX_LIVE: usize = 32;

/// How long a connection stays open after a live item, so the next one finds
/// it open.
const LIVE_LINGER: Duration = Duration::from_secs(120);

/// How long a relay may take to read a goodbye before the socket is dropped.
const GOODBYE_WITHIN: Duration = Duration::from_secs(1);

/// Deposits the outbox holds back.
#[derive(Default)]
pub(super) struct Held {
    pub(super) apart: Apart,
    preferred: Waiting,
}

/// What keeps a publisher running.
#[derive(Default)]
struct Work {
    /// What the relay has to store.
    deposits: Vec<Deposit>,
    /// When it stops waiting for the next live item.
    linger: Option<tokio::time::Instant>,
}

impl Work {
    fn is_done(&self) -> bool {
        self.deposits.is_empty() && self.lingers_until().is_none()
    }

    fn lingers_until(&self) -> Option<tokio::time::Instant> {
        self.linger
            .filter(|until| *until > tokio::time::Instant::now())
    }
}

/// One relay's publisher, as the outbox feeds it.
pub(super) struct Publisher {
    work: watch::Sender<Work>,
    live: mpsc::Sender<Live>,
}

impl Publisher {
    /// Replaces what the relay has to store. A deposit is sealed into a new
    /// packet each time it is listed, so items are compared by id.
    fn set_pending(&self, deposits: Vec<Deposit>) {
        self.work.send_if_modified(|work| {
            let same = work
                .deposits
                .iter()
                .map(|deposit| &deposit.item_id)
                .eq(deposits.iter().map(|deposit| &deposit.item_id));
            if !same {
                work.deposits = deposits;
            }
            !same
        });
    }

    fn linger(&self) {
        self.work
            .send_modify(|work| work.linger = Some(tokio::time::Instant::now() + LIVE_LINGER));
    }
}

/// A live deposit, and when it was dispatched.
struct Live {
    deposit: Deposit,
    at: Instant,
}

impl Hub {
    pub(super) async fn run_outbox(self) {
        let mut waiting = Held::default();
        loop {
            let next = self.dispatch_pending(&mut waiting);
            // A group relay change, such as a Welcome deposit, can release an
            // invite envelope.
            self.invites.kick();
            let wait = next.map_or(OUTBOX_SWEEP, |due| {
                due.saturating_duration_since(Instant::now())
                    .min(OUTBOX_SWEEP)
            });
            let _ = timeout(wait, self.outbox_changed.notified()).await;
        }
    }

    /// Hands each publisher what it has to send, and returns when the next
    /// deposit that is held back is due.
    pub(super) fn dispatch_pending(&self, held: &mut Held) -> Option<Instant> {
        let deposits = match self.client.lock().unwrap().pending_deposits() {
            Ok(deposits) => deposits,
            Err(error) => {
                self.status(format!("outbox unavailable: {error}"));
                return None;
            }
        };
        let now = Instant::now();
        let (deposits, next_copy) = held.apart.release(deposits, now);
        let failing = self.failing.lock().unwrap();
        let (deposits, next_fallback) = held.preferred.release(deposits, &failing, now);
        drop(failing);
        let mut publishers = self.publishers.lock().unwrap();
        let mut pending: HashMap<Lane, Vec<Deposit>> = HashMap::new();
        let mut spent = Vec::new();
        for deposit in deposits {
            let lane = Lane::of(&deposit);
            let protocol = self.publishing.lock().unwrap().get(&lane).copied();
            let publisher = publishers
                .entry(lane.clone())
                .or_insert_with(|| self.publisher(&lane));
            match route::relay_delivery(deposit.delivery, link(protocol)) {
                RelayDelivery::Retire => {
                    spent.push(deposit.item_id);
                    publisher.linger();
                }
                RelayDelivery::Live => {
                    spent.push(deposit.item_id.clone());
                    publisher.linger();
                    let at = Instant::now();
                    let _ = publisher.live.try_send(Live { deposit, at });
                }
                RelayDelivery::Wait | RelayDelivery::Store | RelayDelivery::StoreQuietly => {
                    pending.entry(lane).or_default().push(deposit)
                }
            }
        }
        for (lane, publisher) in publishers.iter() {
            publisher.set_pending(pending.remove(lane).unwrap_or_default());
        }
        drop(publishers);
        if !spent.is_empty() {
            let mut client = self.client.lock().unwrap();
            for item_id in spent {
                client.deposit_confirmed(&item_id);
            }
            self.updates.send(Update::EventsReady);
        }
        next_copy.into_iter().chain(next_fallback).min()
    }

    fn publisher(&self, lane: &Lane) -> Publisher {
        let (work, waiting) = watch::channel(Work::default());
        let (live, signals) = mpsc::channel(MAX_LIVE);
        let (hub, lane) = (self.clone(), lane.clone());
        self.tasks
            .spawn(async move { hub.supervise_publisher(lane, waiting, signals).await });
        Publisher { work, live }
    }

    /// Lets go of the publisher for `lane` if it is `done`. The outbox hands
    /// out work under the same lock, so a deposit is either seen here or
    /// starts another publisher, and never reaches one that is ending.
    fn release_publisher(
        &self,
        lane: &Lane,
        work: &watch::Receiver<Work>,
        done: impl Fn(&Work) -> bool,
    ) -> bool {
        let mut publishers = self.publishers.lock().unwrap();
        let done = done(&work.borrow());
        if done {
            publishers.remove(lane);
            self.publishing.lock().unwrap().remove(lane);
        }
        done
    }

    async fn supervise_publisher(
        self,
        lane: Lane,
        mut work: watch::Receiver<Work>,
        mut live: mpsc::Receiver<Live>,
    ) {
        let mut backoff = INITIAL_BACKOFF;
        let mut published = Published::new(Instant::now());
        loop {
            let started = Instant::now();
            let Err(error) = self
                .serve_publisher(&lane, &mut work, &mut live, &mut published)
                .await
            else {
                return;
            };
            let was_open = self.publishing.lock().unwrap().remove(&lane).is_some();
            // A relay that hangs up with nothing left to store has not failed.
            if was_open
                && self.release_publisher(&lane, &work, |work| published.has_all(&work.deposits))
            {
                return;
            }
            self.status(format!("cannot deliver via {}: {error}", host(&lane.url)));
            if self.failing.lock().unwrap().insert(lane.url.clone()) {
                self.outbox_changed.notify_one();
            }
            if started.elapsed() > HEALTHY {
                backoff = INITIAL_BACKOFF;
            }
            back_off(&mut backoff).await;
            if self.release_publisher(&lane, &work, |work| work.deposits.is_empty()) {
                return;
            }
        }
    }

    /// Publishes on one connection until nothing keeps it open.
    async fn serve_publisher(
        &self,
        lane: &Lane,
        work: &mut watch::Receiver<Work>,
        live: &mut mpsc::Receiver<Live>,
        published: &mut Published,
    ) -> Result<(), LinkError> {
        let url = lane.url.as_str();
        let (mut socket, protocol) = connect(url, &self.tls).await?;
        let opened = Instant::now();
        self.publishing
            .lock()
            .unwrap()
            .insert(lane.clone(), protocol);
        self.failing.lock().unwrap().remove(url);
        let link = link(Some(protocol));
        let mut heartbeat = heartbeat();
        let mut last_seen = Instant::now();
        let mut recheck = interval(OUTBOX_SWEEP);
        published.reconnected(opened);
        loop {
            let due = published.due(&work.borrow_and_update().deposits, Instant::now());
            for deposit in due {
                let carried = route::relay_delivery(deposit.delivery, link);
                publish(&mut socket, &deposit, carried).await?;
            }
            if published.stalled(Instant::now()) {
                return Err(LinkError::Failed(
                    "the relay did not confirm a message".into(),
                ));
            }
            if self.release_publisher(lane, work, Work::is_done) {
                let _ = timeout(GOODBYE_WITHIN, socket.close(None)).await;
                return Ok(());
            }
            let lingers_until = work.borrow().lingers_until();
            tokio::select! {
                _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
                _ = recheck.tick() => {}
                () = sleep_until(lingers_until.unwrap_or_else(tokio::time::Instant::now)),
                    if lingers_until.is_some() => {}
                changed = work.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                }
                Some(Live { deposit, at }) = live.recv() => {
                    // Only on the connection that was open when it was
                    // dispatched; never held for another.
                    if at >= opened {
                        let carried = route::relay_delivery(deposit.delivery, link);
                        publish(&mut socket, &deposit, carried).await?;
                    }
                }
                frame = socket.next() => match received(frame, &mut last_seen)? {
                    Some(ServerFrame::Published { request_id: Some(id) }) => {
                        for item_id in published.stored(&id, Instant::now()) {
                            self.client.lock().unwrap().deposit_confirmed(&item_id);
                        }
                        self.updates.send(Update::EventsReady);
                        self.kick();
                    }
                    Some(ServerFrame::Error { message, request_id }) => {
                        self.status(format!("{} refused a message: {message}", host(url)));
                        if let Some(id) = request_id {
                            published.refused(&id, Instant::now());
                        }
                    }
                    _ => {}
                },
            }
        }
    }
}

fn link(protocol: Option<u32>) -> RelayLink {
    protocol.map_or(RelayLink::Closed, |protocol| RelayLink::Open {
        quiet_and_live: protocol >= wire::PROTOCOL_VERSION,
    })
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
        request_id: &deposit.request_id,
        delivery,
    };
    send(socket, &frame).await
}
