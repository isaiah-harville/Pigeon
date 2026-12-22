// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! At most one push per interval for each mailbox or group reader. A deposit
//! inside the interval gets one push at its end, so mail that arrives just
//! after the phone stopped looking still alerts it.

use std::collections::HashMap;
use std::sync::Mutex;

use tokio::time::{Duration, Instant};

struct Window {
    opened: Instant,
    /// A push is waiting for the interval to end.
    pending: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Due {
    Now,
    /// The caller must call `end_pending` for this window when it ends.
    AtEndOf(Instant),
    AlreadyPending,
}

pub(super) struct Windows {
    interval: Duration,
    open: Mutex<HashMap<String, Window>>,
}

impl Windows {
    pub(super) fn new(interval: Duration) -> Self {
        Self {
            interval,
            open: Mutex::default(),
        }
    }

    /// When to push for a deposit made `now`.
    pub(super) fn deposit(&self, scope: &str, now: Instant) -> Due {
        let mut open = self.open.lock().unwrap();
        match open.get_mut(scope) {
            Some(window) if window.pending => Due::AlreadyPending,
            Some(window) if now < window.opened + self.interval => {
                window.pending = true;
                Due::AtEndOf(window.opened)
            }
            _ => {
                let window = Window {
                    opened: now,
                    pending: false,
                };
                open.insert(scope.to_owned(), window);
                Due::Now
            }
        }
    }

    pub(super) fn end_of(&self, opened: Instant) -> Instant {
        opened + self.interval
    }

    /// Ends the wait in the window opened at `opened`, and says whether that
    /// window is still the scope's. From here a new deposit pushes by itself.
    pub(super) fn end_pending(&self, scope: &str, opened: Instant) -> bool {
        match self.open.lock().unwrap().get_mut(scope) {
            Some(window) if window.opened == opened => {
                window.pending = false;
                true
            }
            _ => false,
        }
    }

    /// Opens a window for a push sent `now`, unless one is open already.
    pub(super) fn reopen(&self, scope: &str, now: Instant) -> bool {
        match self.open.lock().unwrap().get_mut(scope) {
            Some(window) if now >= window.opened + self.interval => {
                window.opened = now;
                true
            }
            _ => false,
        }
    }

    pub(super) fn forget(&self, scope: &str) {
        self.open.lock().unwrap().remove(scope);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.open.lock().unwrap().len()
    }
}
