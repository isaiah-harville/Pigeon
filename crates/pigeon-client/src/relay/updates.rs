// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the hub tells its host, to as many listeners as the host has. Each
//! listener gets every update, so none takes one from another, and holds a
//! bounded amount however long it is not read.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::Notify;

/// Status lines kept for a listener that is not reading. The oldest go first.
const MAX_STATUS_LINES: usize = 256;

/// What the hub reports to its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The client may have events for the host: drain
    /// [`Client::next_event`](crate::client::Client::next_event) and
    /// acknowledge each one.
    EventsReady,
    /// A relay connection's state changed: read [`Hub::relay_states`] and
    /// [`Hub::group_relay_states`] again, or that a relay took a push token
    /// back.
    ///
    /// [`Hub::relay_states`]: super::Hub::relay_states
    /// [`Hub::group_relay_states`]: super::Hub::group_relay_states
    ConnectionsChanged,
    /// A line about relay connectivity, for people and logs.
    Status(String),
}

/// Where a hub sends its updates. It outlives a hub, so a host's listeners
/// carry on when it stops one hub and starts another.
#[derive(Clone, Default)]
pub struct Updates(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    listeners: Vec<Weak<Queue>>,
    closed: bool,
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    changed: Notify,
}

#[derive(Default)]
struct Waiting {
    events_ready: bool,
    connections_changed: bool,
    status: VecDeque<String>,
    ended: bool,
}

impl Queue {
    fn change(&self, change: impl FnOnce(&mut Waiting)) {
        change(&mut self.waiting.lock().unwrap());
        self.changed.notify_waiters();
    }
}

/// One host task's view of the updates.
pub struct Listener(Arc<Queue>);

impl Updates {
    /// A listener for everything from now on. Its first update is
    /// `EventsReady`, for events that were pending before.
    pub fn listen(&self) -> Listener {
        let queue = Arc::new(Queue::default());
        let mut state = self.0.state.lock().unwrap();
        queue.change(|waiting| {
            waiting.events_ready = true;
            waiting.ended = state.closed;
        });
        state.listeners.push(Arc::downgrade(&queue));
        Listener(queue)
    }

    pub(crate) fn send(&self, update: Update) {
        self.each(|waiting| match &update {
            Update::EventsReady => waiting.events_ready = true,
            Update::ConnectionsChanged => waiting.connections_changed = true,
            Update::Status(line) => {
                if waiting.status.len() == MAX_STATUS_LINES {
                    waiting.status.pop_front();
                }
                waiting.status.push_back(line.clone());
            }
        });
    }

    /// Ends every listener, now and from now on.
    pub fn close(&self) {
        self.0.state.lock().unwrap().closed = true;
        self.each(|waiting| waiting.ended = true);
    }

    fn each(&self, change: impl Fn(&mut Waiting)) {
        let mut state = self.0.state.lock().unwrap();
        state.listeners.retain(|listener| {
            let Some(queue) = listener.upgrade() else {
                return false;
            };
            queue.change(&change);
            true
        });
    }
}

impl Listener {
    /// The next update, or `None` once the listener or the client is closed.
    /// `EventsReady` repeats only when there may be new events since it was
    /// last returned.
    pub async fn next(&self) -> Option<Update> {
        loop {
            let changed = self.0.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut waiting = self.0.waiting.lock().unwrap();
                if waiting.ended {
                    return None;
                }
                if std::mem::take(&mut waiting.events_ready) {
                    return Some(Update::EventsReady);
                }
                if std::mem::take(&mut waiting.connections_changed) {
                    return Some(Update::ConnectionsChanged);
                }
                if let Some(line) = waiting.status.pop_front() {
                    return Some(Update::Status(line));
                }
            }
            changed.await;
        }
    }

    /// Ends this listener: a pending and every later [`Listener::next`]
    /// returns `None`.
    pub fn close(&self) {
        self.0.change(|waiting| waiting.ended = true);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn status(line: &str) -> Update {
        Update::Status(line.into())
    }

    async fn quiet(listener: &Listener) -> bool {
        tokio::time::timeout(Duration::from_millis(50), listener.next())
            .await
            .is_err()
    }

    #[tokio::test]
    async fn every_listener_gets_every_update() {
        let updates = Updates::default();
        let (one, two) = (updates.listen(), updates.listen());
        for listener in [&one, &two] {
            assert_eq!(listener.next().await, Some(Update::EventsReady));
        }
        updates.send(status("online"));
        updates.send(Update::EventsReady);
        updates.send(Update::EventsReady);
        for listener in [&one, &two] {
            assert_eq!(listener.next().await, Some(Update::EventsReady));
            assert_eq!(listener.next().await, Some(status("online")));
            assert!(quiet(listener).await);
        }
    }

    #[tokio::test]
    async fn closing_wakes_a_waiting_listener() {
        let updates = Updates::default();
        let (waiting, other) = (Arc::new(updates.listen()), updates.listen());
        waiting.next().await;
        other.next().await;
        let next = tokio::spawn({
            let waiting = waiting.clone();
            async move { waiting.next().await }
        });
        tokio::task::yield_now().await;
        waiting.close();
        assert_eq!(next.await.unwrap(), None);
        assert!(quiet(&other).await, "only the closed one ends");

        updates.close();
        assert_eq!(other.next().await, None);
        assert_eq!(updates.listen().next().await, None);
    }

    #[tokio::test]
    async fn a_listener_nobody_reads_keeps_the_newest_status_lines() {
        let updates = Updates::default();
        let listener = updates.listen();
        for line in 0..1_000 {
            updates.send(status(&line.to_string()));
        }
        listener.next().await;
        assert_eq!(listener.next().await, Some(status("744")));
    }
}
