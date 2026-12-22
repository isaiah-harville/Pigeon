// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How the relay's storage budgets are shared between sources. Deposits are
//! anonymous, so a budget cannot be split between senders. Instead the first
//! half of each budget is open to everyone. In the second half each source
//! address has an allowance that refills at the rate that would fill that half
//! in a week, so one source cannot use up what is left for the others, and a
//! relay that is not under pressure limits no one.

use std::collections::HashMap;

use tokio::time::{Duration, Instant};

const REFILL: Duration = Duration::from_secs(7 * 24 * 3600);
/// A source may spend this share of a budget at once, and always enough for
/// one item.
const BURST_SHARE: u64 = 64;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Budget {
    Mailboxes,
    MailboxQueue,
    OneMailboxBytes,
    MailboxBytes,
    Groups,
    GroupBytes,
    CoordinatorBytes,
    WelcomeBytes,
    BlobBytes,
    InviteBytes,
    PushMailboxes,
}

/// What one request would take from a budget.
#[derive(Clone, Copy, Debug)]
pub struct Demand {
    pub budget: Budget,
    pub used: u64,
    pub limit: u64,
    pub amount: u64,
}

impl Demand {
    pub fn new(budget: Budget, used: usize, limit: usize, amount: usize) -> Self {
        Self {
            budget,
            used: used as u64,
            limit: limit as u64,
            amount: amount as u64,
        }
    }

    pub fn fits(&self) -> bool {
        self.amount == 0 || self.used.saturating_add(self.amount) <= self.limit
    }

    fn is_free(&self) -> bool {
        self.amount == 0 || self.used.saturating_add(self.amount) <= self.limit / 2
    }

    /// How long `amount` takes to refill.
    fn cost(&self, amount: u64) -> Duration {
        REFILL.mul_f64(amount as f64 / (self.limit as f64 / 2.0))
    }
}

/// What one source has spent from the second half of each budget, as the time
/// at which the spending will have refilled.
#[derive(Default)]
pub struct Allowances(HashMap<Budget, Instant>);

impl Allowances {
    /// Spends every demand, or none of them if one does not fit.
    pub fn spend(&mut self, demands: &[Demand], now: Instant) -> bool {
        let mut spent = Vec::new();
        for demand in demands {
            if !demand.fits() {
                return false;
            }
            if demand.is_free() {
                continue;
            }
            let refilled = self.0.get(&demand.budget).copied().unwrap_or(now).max(now)
                + demand.cost(demand.amount);
            let burst = (demand.limit / BURST_SHARE).max(demand.amount);
            if refilled > now + demand.cost(burst) {
                return false;
            }
            spent.push((demand.budget, refilled));
        }
        self.0.extend(spent);
        true
    }

    /// When everything spent has refilled, if anything was.
    pub fn refilled_at(&self) -> Option<Instant> {
        self.0.values().max().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demand(used: usize, amount: usize) -> Demand {
        Demand::new(Budget::MailboxBytes, used, 6400, amount)
    }

    #[test]
    fn the_first_half_is_open_and_the_second_is_rationed() {
        let mut source = Allowances::default();
        let now = Instant::now();
        for used in (0..3200).step_by(100) {
            assert!(source.spend(&[demand(used, 100)], now));
        }
        assert!(source.spend(&[demand(3200, 100)], now));
        assert!(!source.spend(&[demand(3300, 1)], now));
        assert!(Allowances::default().spend(&[demand(3300, 100)], now));
    }

    #[test]
    fn an_allowance_refills_at_half_the_budget_a_week() {
        let mut source = Allowances::default();
        let now = Instant::now();
        assert!(source.spend(&[demand(5000, 100)], now));
        let refilled = REFILL / 32;
        assert!(!source.spend(&[demand(5000, 100)], now + refilled / 2));
        assert!(source.spend(&[demand(5000, 100)], now + refilled));
    }

    #[test]
    fn one_item_larger_than_the_burst_share_still_passes() {
        let mut source = Allowances::default();
        let now = Instant::now();
        assert!(source.spend(&[demand(4000, 1000)], now));
        assert!(!source.spend(&[demand(5000, 1000)], now));
    }

    #[test]
    fn asking_for_nothing_always_passes() {
        let mut source = Allowances::default();
        let now = Instant::now();
        assert!(source.spend(&[demand(5000, 100)], now));
        assert!(!source.spend(&[demand(5000, 1)], now));
        assert!(source.spend(&[demand(9000, 0)], now));
    }

    #[test]
    fn a_refused_request_spends_nothing() {
        let mut source = Allowances::default();
        let full = Demand::new(Budget::Mailboxes, 10, 10, 1);
        assert!(!source.spend(&[demand(5000, 100), full], Instant::now()));
        assert_eq!(source.refilled_at(), None);
    }
}
