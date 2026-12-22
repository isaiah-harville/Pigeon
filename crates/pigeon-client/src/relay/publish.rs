// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The outbox: one publish-only connection per recipient relay. Each watches
//! the deposits still pending for its relay, so what it has to send is
//! bounded by the core's pending set however long the relay is away.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::sync::{mpsc, watch};
use tokio::time::{interval, timeout};

use super::preferred::{Links, Waiting};
use super::wire::{self, ClientFrame, Delivery, ServerFrame};
use super::{
    back_off, connect, heartbeat, host, ping, received, send, Hub, LinkError, Socket, Update,
    HEALTHY, INITIAL_BACKOFF, OUTBOX_SWEEP,
};
use crate::client::Deposit;
use crate::route::{self, RelayDelivery, RelayLink};

/// How long a relay may take to answer a publish, and how long before one it
/// refused is tried again.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
/// Live items waiting for a connection to send them. More are dropped: a
/// typing indicator is worth nothing late.
const MAX_LIVE: usize = 32;

/// One relay's publisher, as the outbox feeds it.
pub(super) struct Publisher {
    pending: watch::Sender<Vec<Deposit>>,
    live: mpsc::Sender<Live>,
}

impl Publisher {
    /// Replaces what the relay has to store. A deposit is sealed into a new
    /// packet each time it is listed, so items are compared by id.
    fn set_pending(&self, deposits: Vec<Deposit>) {
        self.pending.send_if_modified(|current| {
            let same = current
                .iter()
                .map(|deposit| &deposit.item_id)
                .eq(deposits.iter().map(|deposit| &deposit.item_id));
            if !same {
                *current = deposits;
            }
            !same
        });
    }
}

/// A live deposit, and when it was dispatched.
struct Live {
    deposit: Deposit,
    at: Instant,
}

impl Hub {
    pub(super) async fn run_outbox(self) {
        let mut waiting = Waiting::default();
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

    /// Hands each publisher what it has to send, and returns when a deposit
    /// that waits for a preferred relay is due elsewhere.
    fn dispatch_pending(&self, waiting: &mut Waiting) -> Option<Instant> {
        let deposits = match self.client.lock().unwrap().pending_deposits() {
            Ok(deposits) => deposits,
            Err(error) => {
                self.status(format!("outbox unavailable: {error}"));
                return None;
            }
        };
        let (deposits, next) = waiting.release(
            deposits,
            &Links {
                failing: &self.failing.lock().unwrap(),
                open: &self.publishing.lock().unwrap(),
            },
            Instant::now(),
        );
        let mut publishers = self.publishers.lock().unwrap();
        let mut pending: HashMap<String, Vec<Deposit>> = HashMap::new();
        let mut spent = Vec::new();
        for deposit in deposits {
            let protocol = self
                .publishing
                .lock()
                .unwrap()
                .get(&deposit.relay_url)
                .copied();
            let publisher = publishers
                .entry(deposit.relay_url.clone())
                .or_insert_with(|| self.publisher(&deposit.relay_url));
            match route::relay_delivery(deposit.delivery, link(protocol)) {
                RelayDelivery::Retire => spent.push(deposit.item_id),
                RelayDelivery::Live => {
                    spent.push(deposit.item_id.clone());
                    let at = Instant::now();
                    let _ = publisher.live.try_send(Live { deposit, at });
                }
                RelayDelivery::Wait | RelayDelivery::Store | RelayDelivery::StoreQuietly => pending
                    .entry(deposit.relay_url.clone())
                    .or_default()
                    .push(deposit),
            }
        }
        for (url, publisher) in publishers.iter() {
            publisher.set_pending(pending.remove(url).unwrap_or_default());
        }
        drop(publishers);
        if !spent.is_empty() {
            let mut client = self.client.lock().unwrap();
            for item_id in spent {
                client.deposit_confirmed(&item_id);
            }
            self.updates.send(Update::EventsReady);
        }
        next
    }

    fn publisher(&self, url: &str) -> Publisher {
        let (pending, waiting) = watch::channel(Vec::new());
        let (live, signals) = mpsc::channel(MAX_LIVE);
        let (hub, url) = (self.clone(), url.to_owned());
        self.tasks
            .spawn(async move { hub.supervise_publisher(url, waiting, signals).await });
        Publisher { pending, live }
    }

    async fn supervise_publisher(
        self,
        url: String,
        mut pending: watch::Receiver<Vec<Deposit>>,
        mut live: mpsc::Receiver<Live>,
    ) {
        let mut backoff = INITIAL_BACKOFF;
        loop {
            let started = Instant::now();
            let served = self.serve_publisher(&url, &mut pending, &mut live).await;
            self.publishing.lock().unwrap().remove(&url);
            match served {
                Ok(()) => return,
                Err(error) => self.status(format!("cannot deliver via {}: {error}", host(&url))),
            }
            if self.failing.lock().unwrap().insert(url.clone()) {
                self.outbox_changed.notify_one();
            }
            if started.elapsed() > HEALTHY {
                backoff = INITIAL_BACKOFF;
            }
            back_off(&mut backoff).await;
        }
    }

    async fn serve_publisher(
        &self,
        url: &str,
        pending: &mut watch::Receiver<Vec<Deposit>>,
        live: &mut mpsc::Receiver<Live>,
    ) -> Result<(), LinkError> {
        let (mut socket, protocol) = connect(url, &self.tls).await?;
        let opened = Instant::now();
        self.publishing
            .lock()
            .unwrap()
            .insert(url.to_owned(), protocol);
        self.failing.lock().unwrap().remove(url);
        let link = link(Some(protocol));
        let mut heartbeat = heartbeat();
        let mut last_seen = Instant::now();
        let mut recheck = interval(OUTBOX_SWEEP);
        let mut published = Published::new(opened);
        loop {
            let due = published.due(&pending.borrow_and_update(), Instant::now());
            for deposit in due {
                let carried = route::relay_delivery(deposit.delivery, link);
                publish(&mut socket, &deposit, carried).await?;
            }
            if published.stalled(Instant::now()) {
                return Err(LinkError::Failed(
                    "the relay did not confirm a message".into(),
                ));
            }
            tokio::select! {
                _ = heartbeat.tick() => ping(&mut socket, last_seen).await?,
                _ = recheck.tick() => {}
                changed = pending.changed() => {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    None,
    Stored,
    Refused,
}

/// What one connection published and what the relay answered, by item id.
struct Published {
    items: HashMap<String, (String, Answer, Instant)>,
    last_answer: Instant,
}

impl Published {
    fn new(opened: Instant) -> Self {
        Self {
            items: HashMap::new(),
            last_answer: opened,
        }
    }

    /// The pending deposits to publish now: each once, and one the relay
    /// refused again after a while. They count as published from `now`.
    fn due(&mut self, pending: &[Deposit], now: Instant) -> Vec<Deposit> {
        self.items
            .retain(|id, _| pending.iter().any(|deposit| deposit.item_id == *id));
        let due: Vec<_> = pending
            .iter()
            .filter(|deposit| match self.items.get(&deposit.item_id) {
                None => true,
                Some((_, answer, at)) => *answer == Answer::Refused && now - *at > ANSWER_WITHIN,
            })
            .cloned()
            .collect();
        for deposit in &due {
            self.items.insert(
                deposit.item_id.clone(),
                (deposit.request_id.clone(), Answer::None, now),
            );
        }
        due
    }

    /// Whether the relay left a publish unanswered and answers nothing else
    /// either.
    fn stalled(&self, now: Instant) -> bool {
        now - self.last_answer > ANSWER_WITHIN
            && self
                .items
                .values()
                .any(|(_, answer, at)| *answer == Answer::None && now - *at > ANSWER_WITHIN)
    }

    /// The relay stored `request_id`. Returns the items it retires; each
    /// stays noted until it leaves the pending set, so it is not published
    /// again meanwhile.
    fn stored(&mut self, request_id: &str, now: Instant) -> Vec<String> {
        self.answer(request_id, Answer::Stored, now)
    }

    fn refused(&mut self, request_id: &str, now: Instant) {
        self.answer(request_id, Answer::Refused, now);
    }

    fn answer(&mut self, request_id: &str, given: Answer, now: Instant) -> Vec<String> {
        self.last_answer = now;
        let mut answered = Vec::new();
        for (item_id, (request, answer, at)) in &mut self.items {
            if request == request_id {
                (*answer, *at) = (given, now);
                answered.push(item_id.clone());
            }
        }
        answered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deposit(id: &str) -> Deposit {
        Deposit {
            item_id: id.into(),
            request_id: format!("request-{id}"),
            relay_url: "wss://relay.example/ws".into(),
            recipient: [1; 32],
            frame: String::new(),
            delivery: Default::default(),
            fallback: false,
        }
    }

    fn ids(deposits: Vec<Deposit>) -> Vec<String> {
        deposits.into_iter().map(|d| d.item_id).collect()
    }

    const LATER: Duration = Duration::from_secs(31);

    #[test]
    fn an_item_is_published_once_until_it_leaves_the_pending_set() {
        let start = Instant::now();
        let mut published = Published::new(start);
        let pending = [deposit("a"), deposit("b")];
        assert_eq!(ids(published.due(&pending, start)), ["a", "b"]);
        assert!(published.due(&pending, start + LATER).is_empty());
        assert_eq!(published.stored("request-a", start + LATER), ["a"]);
        assert!(published.due(&pending, start + LATER * 2).is_empty());
        assert!(published.due(&[], start + LATER * 2).is_empty());
        assert_eq!(ids(published.due(&pending, start + LATER * 2)), ["a", "b"]);
    }

    #[test]
    fn a_refused_item_is_published_again_after_a_while() {
        let start = Instant::now();
        let mut published = Published::new(start);
        let pending = [deposit("a")];
        published.due(&pending, start);
        published.refused("request-a", start);
        assert!(published.due(&pending, start).is_empty());
        assert!(!published.stalled(start + LATER));
        assert_eq!(ids(published.due(&pending, start + LATER)), ["a"]);
    }

    #[test]
    fn a_relay_stalls_only_when_it_answers_nothing() {
        let start = Instant::now();
        let mut published = Published::new(start);
        assert!(!published.stalled(start + LATER), "nothing was asked");
        published.due(&[deposit("a"), deposit("b")], start);
        assert!(!published.stalled(start));
        assert!(published.stalled(start + LATER));
        published.stored("request-a", start + LATER);
        assert!(!published.stalled(start + LATER), "it still answers");
        assert!(published.stalled(start + LATER * 2));
    }
}
