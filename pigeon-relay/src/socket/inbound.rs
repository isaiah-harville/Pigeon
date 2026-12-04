// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Bounds how many bytes a client can make the relay buffer for one message.
//!
//! tungstenite buffers a message until it is complete, so its own limit is the
//! memory a client can pin. That limit is fixed when the socket is created.
//! `LimitedRead` sits under tungstenite and fails the read once the bytes
//! received since the last delivered message pass the current limit, which the
//! socket raises after authentication. tungstenite reads at most 4 KiB at a
//! time, so buffering stays within the limit plus one read.

use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub(super) struct InboundBudget {
    received: AtomicUsize,
    limit: AtomicUsize,
}

impl InboundBudget {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            received: AtomicUsize::new(0),
            limit: AtomicUsize::new(limit),
        }
    }

    pub(super) fn set_limit(&self, limit: usize) {
        self.limit.store(limit, Ordering::Relaxed);
    }

    pub(super) fn message_delivered(&self) {
        self.received.store(0, Ordering::Relaxed);
    }

    fn exhausted(&self) -> bool {
        self.received.load(Ordering::Relaxed) > self.limit.load(Ordering::Relaxed)
    }

    fn record(&self, bytes: usize) {
        self.received.fetch_add(bytes, Ordering::Relaxed);
    }
}

pub(super) struct LimitedRead<S> {
    inner: S,
    budget: Arc<InboundBudget>,
}

impl<S> LimitedRead<S> {
    pub(super) fn new(inner: S, budget: Arc<InboundBudget>) -> Self {
        Self { inner, budget }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for LimitedRead<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.budget.exhausted() {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "message exceeds the connection's limit",
            )));
        }
        let before = buffer.filled().len();
        let result = Pin::new(&mut this.inner).poll_read(context, buffer);
        if result.is_ready() {
            this.budget.record(buffer.filled().len() - before);
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for LimitedRead<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(context, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;

    #[tokio::test]
    async fn reads_fail_once_one_message_passes_the_limit_and_reset_on_delivery() {
        let budget = Arc::new(InboundBudget::new(8));
        let mut reader = LimitedRead::new(&[0_u8; 64][..], budget.clone());
        let mut chunk = [0_u8; 8];
        reader.read_exact(&mut chunk).await.unwrap();
        budget.message_delivered();
        reader.read_exact(&mut chunk).await.unwrap();
        reader.read_exact(&mut [0_u8; 1]).await.unwrap();
        let error = reader.read_exact(&mut [0_u8; 1]).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        budget.set_limit(64);
        reader.read_exact(&mut [0_u8; 1]).await.unwrap();
    }
}
