// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! When a connection last moved bytes in each direction, so a peer that is
//! gone can be told from one that is only slow. Bytes count, not messages: a
//! large frame on a slow link makes steady progress long before it completes.

use std::sync::Mutex;

use tokio::time::{sleep_until, Duration, Instant};

pub(super) struct Activity {
    pub(super) read: Moment,
    pub(super) written: Moment,
}

impl Activity {
    pub(super) fn new() -> Self {
        Self {
            read: Moment::now(),
            written: Moment::now(),
        }
    }
}

pub(super) struct Moment(Mutex<Instant>);

impl Moment {
    fn now() -> Self {
        Self(Mutex::new(Instant::now()))
    }

    pub(super) fn mark(&self) {
        *self.0.lock().unwrap() = Instant::now();
    }

    /// Waits until `quiet` has passed with no mark, counting from this call.
    pub(super) async fn quiet_for(&self, quiet: Duration) {
        let called = Instant::now();
        loop {
            let deadline = called.max(*self.0.lock().unwrap()) + quiet;
            if deadline <= Instant::now() {
                return;
            }
            sleep_until(deadline).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn quiet_starts_over_at_each_mark() {
        let moment = Moment::now();
        let started = Instant::now();
        let mark = async {
            tokio::time::sleep(Duration::from_secs(40)).await;
            moment.mark();
        };
        tokio::join!(moment.quiet_for(Duration::from_secs(60)), mark);
        assert_eq!(started.elapsed().as_secs(), 100);
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_before_the_wait_does_not_count() {
        let moment = Moment::now();
        tokio::time::sleep(Duration::from_secs(500)).await;
        let started = Instant::now();
        moment.quiet_for(Duration::from_secs(60)).await;
        assert_eq!(started.elapsed().as_secs(), 60);
    }
}
