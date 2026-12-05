// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The per-connection budget for live frames (mailbox `live` publishes and
//! group `signal`s). They are never stored, so the only cost a sender can
//! impose is fan-out; a typing indicator needs about one every few seconds.

use std::time::{Duration, Instant};

pub const MAX_SIGNALS_PER_WINDOW: u32 = 20;
const SIGNAL_WINDOW: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct SignalBudget {
    window: Option<(Instant, u32)>,
}

impl SignalBudget {
    /// Spends one signal at `now`, or says the connection has used its
    /// window's share.
    pub fn admit(&mut self, now: Instant) -> bool {
        let (started, sent) = self.window.get_or_insert((now, 0));
        if now.duration_since(*started) >= SIGNAL_WINDOW {
            *started = now;
            *sent = 0;
        }
        if *sent >= MAX_SIGNALS_PER_WINDOW {
            return false;
        }
        *sent += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_gets_a_fixed_number_of_signals_per_window() {
        let mut budget = SignalBudget::default();
        let start = Instant::now();
        for _ in 0..MAX_SIGNALS_PER_WINDOW {
            assert!(budget.admit(start));
        }
        assert!(!budget.admit(start + Duration::from_secs(9)));
        assert!(budget.admit(start + SIGNAL_WINDOW));
    }
}
