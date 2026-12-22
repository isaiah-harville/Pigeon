// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A contact's preferred relay goes first. Their other relays get a deposit
//! only when the preferred one cannot be reached or has not stored it soon, so
//! a relay that is down delays a message and never holds it.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use pigeon_core::wire_proto::OutboundDelivery;

use crate::client::Deposit;

/// How long the preferred relay has a deposit to itself.
const ALONE: Duration = Duration::from_secs(10);

/// What the outbox knows about the relays it publishes to.
pub(super) struct Links<'a> {
    /// Relays whose last connection failed.
    pub failing: &'a HashSet<String>,
    /// Relays with an open connection, by protocol.
    pub open: &'a HashMap<String, u32>,
}

/// When each item that waits for a preferred relay was first seen.
#[derive(Default)]
pub(super) struct Waiting(HashMap<String, Instant>);

impl Waiting {
    /// The deposits to publish at `now`, and when more of them are due.
    pub(super) fn release(
        &mut self,
        deposits: Vec<Deposit>,
        links: &Links,
        now: Instant,
    ) -> (Vec<Deposit>, Option<Instant>) {
        let preferred: HashMap<String, String> = deposits
            .iter()
            .filter(|deposit| !deposit.fallback)
            .map(|deposit| (deposit.item_id.clone(), deposit.relay_url.clone()))
            .collect();
        self.0.retain(|item_id, _| preferred.contains_key(item_id));
        let mut next = None;
        let released = deposits
            .into_iter()
            .filter(|deposit| {
                let Some(first) = preferred.get(&deposit.item_id).filter(|_| deposit.fallback)
                else {
                    return true;
                };
                // A live item is sent once or never, so it cannot wait.
                if deposit.delivery == OutboundDelivery::Live {
                    return !links.open.contains_key(first);
                }
                let due = *self.0.entry(deposit.item_id.clone()).or_insert(now) + ALONE;
                if links.failing.contains(first) || due <= now {
                    return true;
                }
                next = Some(next.map_or(due, |next: Instant| next.min(due)));
                false
            })
            .collect();
        (released, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "wss://preferred.example/ws";
    const OTHER: &str = "wss://other.example/ws";

    fn item(id: &str, delivery: OutboundDelivery) -> Vec<Deposit> {
        [(FIRST, false), (OTHER, true)]
            .map(|(relay_url, fallback)| Deposit {
                item_id: id.into(),
                request_id: format!("request-{id}"),
                relay_url: relay_url.into(),
                recipient: [1; 32],
                frame: String::new(),
                delivery,
                fallback,
            })
            .into()
    }

    fn relays(released: &[Deposit]) -> Vec<&str> {
        released.iter().map(|d| d.relay_url.as_str()).collect()
    }

    #[test]
    fn the_other_relays_wait_for_the_preferred_one_and_then_take_over() {
        let start = Instant::now();
        let (failing, open) = (HashSet::new(), HashMap::from([(FIRST.to_owned(), 6)]));
        let links = Links {
            failing: &failing,
            open: &open,
        };
        let mut waiting = Waiting::default();
        let stored = || item("a", OutboundDelivery::Unspecified);

        let (released, next) = waiting.release(stored(), &links, start);
        assert_eq!(relays(&released), [FIRST]);
        assert_eq!(next, Some(start + ALONE));
        let (released, next) = waiting.release(stored(), &links, start + ALONE);
        assert_eq!(relays(&released), [FIRST, OTHER]);
        assert_eq!(next, None);

        waiting.release(Vec::new(), &links, start + ALONE);
        let (released, _) = waiting.release(stored(), &links, start + ALONE);
        assert_eq!(relays(&released), [FIRST], "a new item waits on its own");
    }

    #[test]
    fn a_preferred_relay_that_is_down_holds_nothing() {
        let (failing, open) = (HashSet::from([FIRST.to_owned()]), HashMap::new());
        let links = Links {
            failing: &failing,
            open: &open,
        };
        let mut waiting = Waiting::default();
        for delivery in [OutboundDelivery::Unspecified, OutboundDelivery::Live] {
            let (released, _) = waiting.release(item("a", delivery), &links, Instant::now());
            assert_eq!(relays(&released), [FIRST, OTHER], "{delivery:?}");
        }
    }

    #[test]
    fn typing_goes_to_the_preferred_relay_alone_while_it_is_connected() {
        let (failing, open) = (HashSet::new(), HashMap::from([(FIRST.to_owned(), 6)]));
        let links = Links {
            failing: &failing,
            open: &open,
        };
        let live = item("a", OutboundDelivery::Live);
        let (released, next) = Waiting::default().release(live, &links, Instant::now());
        assert_eq!(relays(&released), [FIRST]);
        assert_eq!(next, None);
    }
}
