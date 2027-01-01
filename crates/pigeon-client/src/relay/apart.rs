// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Copies for this user's own devices leave later than the message they copy,
//! each after a random while, and on a connection of their own. A relay that
//! got both at once would learn which mailboxes belong to one person.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use crate::client::Deposit;

const DELAY_MS: RangeInclusive<u64> = 2_000..=30_000;

/// A connection that publishes to one relay. Deposits for this user's own
/// devices never share one with the rest.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Lane {
    pub(super) url: String,
    pub(super) to_own_devices: bool,
}

impl Lane {
    pub(super) fn of(deposit: &Deposit) -> Self {
        Self {
            url: deposit.relay_url.clone(),
            to_own_devices: deposit.to_own_device,
        }
    }
}

/// When each item for one of the user's own devices leaves.
pub(super) struct Apart {
    due: HashMap<String, Instant>,
    delay: Box<dyn FnMut() -> Duration + Send>,
}

impl Default for Apart {
    fn default() -> Self {
        Self::after(random_delay)
    }
}

impl Apart {
    pub(super) fn after(delay: impl FnMut() -> Duration + Send + 'static) -> Self {
        Self {
            due: HashMap::new(),
            delay: Box::new(delay),
        }
    }

    /// The deposits that may leave at `now`, and when the next one may.
    pub(super) fn release(
        &mut self,
        deposits: Vec<Deposit>,
        now: Instant,
    ) -> (Vec<Deposit>, Option<Instant>) {
        let held = std::mem::take(&mut self.due);
        let mut last: HashMap<[u8; 32], Instant> = HashMap::new();
        let mut next: Option<Instant> = None;
        let released = deposits
            .into_iter()
            .filter(|deposit| {
                if !deposit.to_own_device || deposit.at_once {
                    return true;
                }
                let known = self
                    .due
                    .get(&deposit.item_id)
                    .or(held.get(&deposit.item_id));
                let due = known.copied().unwrap_or_else(|| now + (self.delay)());
                let last = last.entry(deposit.recipient).or_insert(due);
                *last = due.max(*last);
                let due = *last;
                self.due.insert(deposit.item_id.clone(), due);
                if due > now {
                    next = Some(next.map_or(due, |next| next.min(due)));
                }
                due <= now
            })
            .collect();
        (released, next)
    }
}

fn random_delay() -> Duration {
    let mut bytes = [0; 8];
    getrandom::getrandom(&mut bytes).expect("OS entropy source failed");
    let span = DELAY_MS.end() - DELAY_MS.start() + 1;
    Duration::from_millis(DELAY_MS.start() + u64::from_le_bytes(bytes) % span)
}

#[cfg(test)]
mod tests {
    use pigeon_core::wire_proto::OutboundDelivery;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn deposit(id: &str, recipient: u8, to_own_device: bool) -> Deposit {
        Deposit {
            item_id: id.into(),
            request_id: format!("request-{id}"),
            relay_url: "wss://relay.example/ws".into(),
            recipient: [recipient; 32],
            frame: String::new(),
            delivery: OutboundDelivery::Unspecified,
            fallback: false,
            to_own_device,
            at_once: false,
        }
    }

    fn ids(released: &[Deposit]) -> Vec<&str> {
        released.iter().map(|d| d.item_id.as_str()).collect()
    }

    #[test]
    fn copies_for_own_devices_leave_later_and_nothing_else_waits() {
        let start = Instant::now();
        let mut apart = Apart::after(|| 5 * SECOND);
        let pending = || vec![deposit("m", 1, false), deposit("m#own", 2, true)];

        let (released, next) = apart.release(pending(), start);
        assert_eq!(ids(&released), ["m"]);
        assert_eq!(next, Some(start + 5 * SECOND));

        let (released, next) = apart.release(pending(), start + 5 * SECOND);
        assert_eq!(ids(&released), ["m", "m#own"]);
        assert_eq!(next, None);
    }

    #[test]
    fn what_goes_at_once_does_not_wait_for_earlier_copies_or_hold_later_ones() {
        let start = Instant::now();
        let mut apart = Apart::after(|| 5 * SECOND);
        let mut notice = deposit("linked", 2, true);
        notice.at_once = true;
        let pending = vec![notice, deposit("copy", 2, true)];
        let (released, next) = apart.release(pending, start);
        assert_eq!(ids(&released), ["linked"]);
        assert_eq!(next, Some(start + 5 * SECOND));
    }

    #[test]
    fn a_device_gets_its_copies_in_order() {
        let start = Instant::now();
        let mut delays = [9, 2, 2].map(|seconds| seconds * SECOND).into_iter();
        let mut apart = Apart::after(move || delays.next().unwrap());
        let pending = || {
            vec![
                deposit("first", 2, true),
                deposit("second", 2, true),
                deposit("elsewhere", 3, true),
            ]
        };
        apart.release(pending(), start);
        let (released, next) = apart.release(pending(), start + 3 * SECOND);
        assert_eq!(ids(&released), ["elsewhere"]);
        assert_eq!(next, Some(start + 9 * SECOND));
        let (released, _) = apart.release(pending(), start + 9 * SECOND);
        assert_eq!(ids(&released), ["first", "second", "elsewhere"]);
    }

    #[test]
    fn a_copy_for_several_relays_leaves_for_all_of_them_at_once() {
        let start = Instant::now();
        let mut delays = [2, 9].map(|seconds| seconds * SECOND).into_iter();
        let mut apart = Apart::after(move || delays.next().unwrap());
        let pending = || vec![deposit("m#own", 2, true), deposit("m#own", 2, true)];
        apart.release(pending(), start);
        let (released, _) = apart.release(pending(), start + 2 * SECOND);
        assert_eq!(released.len(), 2);
    }

    #[test]
    fn delays_are_spread_over_the_whole_range() {
        let delays: Vec<_> = (0..200).map(|_| random_delay()).collect();
        assert!(
            delays
                .iter()
                .all(|delay| (2 * SECOND..=30 * SECOND).contains(delay))
        );
        assert!(delays.iter().any(|delay| *delay < 9 * SECOND));
        assert!(delays.iter().any(|delay| *delay > 23 * SECOND));
    }
}
