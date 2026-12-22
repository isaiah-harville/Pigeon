// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;

use tokio::sync::{watch, Mutex};

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    /// Bytes of the file done so far. It falls back to 0 when an upload moves
    /// on to another relay.
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Default)]
struct State {
    progress: Option<TransferProgress>,
    ended: bool,
}

/// A handle on one upload or fetch, made before it and passed to it, to show
/// its progress or cancel it.
#[derive(uniffi::Object)]
pub struct AttachmentTransfer {
    state: watch::Sender<State>,
    seen: Mutex<watch::Receiver<State>>,
    cancelled: watch::Sender<bool>,
}

#[uniffi::export]
impl AttachmentTransfer {
    #[uniffi::constructor]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Arc<Self> {
        let (state, seen) = watch::channel(State::default());
        Arc::new(Self {
            state,
            seen: Mutex::new(seen),
            cancelled: watch::channel(false).0,
        })
    }

    /// Ends the transfer, which then fails with `Cancelled`. A fetch leaves no
    /// file behind. Before the transfer started, it never starts.
    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
        self.end();
    }

    /// Waits until more is done, and returns the newest count, or nothing once
    /// the transfer has ended.
    pub async fn next_progress(&self) -> Option<TransferProgress> {
        let mut seen = self.seen.lock().await;
        loop {
            {
                let changed = seen.has_changed().unwrap_or(false);
                let state = *seen.borrow_and_update();
                if changed && state.progress.is_some() && !state.ended {
                    return state.progress;
                }
                if state.ended {
                    return None;
                }
            }
            seen.changed().await.ok()?;
            seen.mark_changed();
        }
    }
}

/// Ends a transfer's progress when the call it was passed to returns, however
/// it does.
pub(super) struct EndsWith(pub(super) Arc<AttachmentTransfer>);

impl Drop for EndsWith {
    fn drop(&mut self) {
        self.0.end();
    }
}

impl AttachmentTransfer {
    pub(super) fn report(&self, done: u64, total: u64) {
        self.state.send_modify(|state| {
            state.progress = Some(TransferProgress { done, total });
        });
    }

    fn end(&self) {
        self.state.send_modify(|state| state.ended = true);
    }

    pub(super) async fn cancelled(&self) {
        let mut cancelled = self.cancelled.subscribe();
        let _ = cancelled.wait_for(|cancelled| *cancelled).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn progress_comes_in_order_and_ends_with_the_transfer() {
        let transfer = AttachmentTransfer::new();
        let at = |done| Some(TransferProgress { done, total: 9 });
        transfer.report(0, 9);
        assert_eq!(transfer.next_progress().await, at(0));
        transfer.report(3, 9);
        transfer.report(9, 9);
        assert_eq!(transfer.next_progress().await, at(9), "the newest");
        let waiting = tokio::spawn({
            let transfer = transfer.clone();
            async move { transfer.next_progress().await }
        });
        tokio::task::yield_now().await;
        transfer.end();
        assert_eq!(waiting.await.unwrap(), None);
        assert_eq!(transfer.next_progress().await, None);
    }

    #[tokio::test]
    async fn a_transfer_cancelled_early_is_cancelled() {
        let transfer = AttachmentTransfer::new();
        transfer.cancel();
        transfer.cancelled().await;
        assert_eq!(transfer.next_progress().await, None);
    }
}
