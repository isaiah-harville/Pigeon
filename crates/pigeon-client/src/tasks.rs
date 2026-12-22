// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Background tasks that end together. A task may start others; once
//! [`Tasks::stop`] returns, every one of them has been dropped, along with
//! whatever it held.

use std::future::Future;
use std::sync::{Arc, Mutex};

use tokio::task::{AbortHandle, JoinSet};

#[derive(Clone, Default)]
pub struct Tasks(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    running: JoinSet<()>,
    stopped: bool,
}

impl Tasks {
    /// Runs `task` on the current tokio runtime. After [`Tasks::stop`] it is
    /// ended before it does anything.
    pub fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        let mut state = self.0.lock().unwrap();
        while state.running.try_join_next().is_some() {}
        let handle = state.running.spawn(task);
        if state.stopped {
            handle.abort();
        }
        handle
    }

    /// Ends every task at its next await point and waits until all are gone.
    pub async fn stop(&self) {
        loop {
            let mut running = {
                let mut state = self.0.lock().unwrap();
                state.stopped = true;
                std::mem::take(&mut state.running)
            };
            if running.is_empty() {
                return;
            }
            running.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopping_drops_every_task_and_the_ones_they_start() {
        let tasks = Tasks::default();
        let held = Arc::new(());
        for _ in 0..3 {
            let (nested, held) = (tasks.clone(), held.clone());
            tasks.spawn(async move {
                loop {
                    let held = held.clone();
                    nested.spawn(async move {
                        let _held = held;
                        std::future::pending::<()>().await;
                    });
                    tokio::task::yield_now().await;
                }
            });
        }
        tokio::task::yield_now().await;
        assert!(Arc::strong_count(&held) > 3, "the tasks run");

        tasks.stop().await;
        assert_eq!(Arc::strong_count(&held), 1);

        let late = held.clone();
        tasks.spawn(async move {
            let _late = late;
            std::future::pending::<()>().await;
        });
        tasks.stop().await;
        assert_eq!(Arc::strong_count(&held), 1, "nothing starts afterwards");
    }
}
