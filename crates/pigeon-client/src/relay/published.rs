// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a publisher sent its relay, and which of it the relay stored.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::client::Deposit;

/// How long a relay may take to answer a publish, and how long before one it
/// refused is tried again.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    None,
    Stored,
    Refused,
}

/// What was published and what the relay answered, by item id.
pub(super) struct Published {
    items: HashMap<String, (String, Answer, Instant)>,
    last_answer: Instant,
}

impl Published {
    pub(super) fn new(opened: Instant) -> Self {
        Self {
            items: HashMap::new(),
            last_answer: opened,
        }
    }

    /// A new connection asks again for everything but what the relay stored.
    pub(super) fn reconnected(&mut self, opened: Instant) {
        self.items
            .retain(|_, (_, answer, _)| *answer == Answer::Stored);
        self.last_answer = opened;
    }

    /// Whether the relay stored every one of `deposits`.
    pub(super) fn has_all(&self, deposits: &[Deposit]) -> bool {
        deposits.iter().all(|deposit| {
            self.items
                .get(&deposit.item_id)
                .is_some_and(|(_, answer, _)| *answer == Answer::Stored)
        })
    }

    /// The pending deposits to publish now: each once, and one the relay
    /// refused again after a while. They count as published from `now`.
    pub(super) fn due(&mut self, pending: &[Deposit], now: Instant) -> Vec<Deposit> {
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
    pub(super) fn stalled(&self, now: Instant) -> bool {
        now - self.last_answer > ANSWER_WITHIN
            && self
                .items
                .values()
                .any(|(_, answer, at)| *answer == Answer::None && now - *at > ANSWER_WITHIN)
    }

    /// The relay stored `request_id`. Returns the items it retires; each
    /// stays noted until it leaves the pending set, so it is not published
    /// again meanwhile.
    pub(super) fn stored(&mut self, request_id: &str, now: Instant) -> Vec<String> {
        self.answer(request_id, Answer::Stored, now)
    }

    pub(super) fn refused(&mut self, request_id: &str, now: Instant) {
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
            to_own_device: false,
            at_once: false,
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
    fn a_new_connection_publishes_again_only_what_the_relay_has_not_stored() {
        let start = Instant::now();
        let mut published = Published::new(start);
        let pending = [deposit("a"), deposit("b")];
        published.due(&pending, start);
        published.stored("request-a", start);
        assert!(!published.has_all(&pending));
        published.reconnected(start);
        assert_eq!(ids(published.due(&pending, start)), ["b"]);
        published.stored("request-b", start);
        assert!(published.has_all(&pending));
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
