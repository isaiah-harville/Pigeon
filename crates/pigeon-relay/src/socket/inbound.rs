// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Bounds how many bytes a client can make the relay buffer for one message,
//! per socket and across the relay.
//!
//! tungstenite buffers a message until it is complete, so its own limit is the
//! memory a client can pin. That limit is fixed when the socket is created.
//! `LimitedRead` sits under tungstenite and never reads past the bytes the
//! socket may hold: its current limit, which rises after authentication.
//!
//! Each socket holds its pre-authentication limit on its own. Bytes beyond
//! that, which only an authenticated group socket reaches, are first reserved
//! from a relay-wide byte semaphore in `BUDGET_CHUNK` steps. The socket keeps
//! them until it releases them, when its message has been processed or the
//! socket closes. A socket that cannot reserve more within `BUDGET_WAIT`
//! fails its read and closes, which returns its own reservation, so sockets
//! that block each other cannot wait forever.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{ready, Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{AcquireError, OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, Duration, Sleep};

use super::activity::Activity;

const BUDGET_CHUNK: usize = 64 * 1024;

/// Processing one message takes milliseconds, so a socket that waits this long
/// is behind sockets that are slow to finish sending, not behind the relay.
const BUDGET_WAIT: Duration = Duration::from_secs(5);

type Acquire = Pin<Box<dyn Future<Output = Result<OwnedSemaphorePermit, AcquireError>> + Send>>;

pub(super) struct InboundBudget {
    shared: Arc<Semaphore>,
    free: usize,
    state: Mutex<State>,
}

struct State {
    limit: usize,
    received: usize,
    reserved: Option<OwnedSemaphorePermit>,
    waiting: Option<(Acquire, Pin<Box<Sleep>>)>,
}

impl InboundBudget {
    /// `free` is both the bytes the socket may hold without reserving any
    /// from `shared` and its starting limit.
    pub(super) fn new(shared: Arc<Semaphore>, free: usize) -> Self {
        Self {
            shared,
            free,
            state: Mutex::new(State {
                limit: free,
                received: 0,
                reserved: None,
                waiting: None,
            }),
        }
    }

    pub(super) fn set_limit(&self, limit: usize) {
        self.state.lock().unwrap().limit = limit.max(self.free);
    }

    /// Forgets the bytes read so far and returns their reservation.
    pub(super) fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.received = 0;
        state.reserved = None;
        state.waiting = None;
    }

    #[cfg(test)]
    fn reserved(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .reserved
            .as_ref()
            .map_or(0, OwnedSemaphorePermit::num_permits)
    }

    #[cfg(test)]
    fn charged(&self) -> usize {
        let received = self.state.lock().unwrap().received;
        received.saturating_sub(self.free)
    }

    /// How many more bytes the socket may read now, reserving budget first
    /// when it needs some.
    fn poll_allowance(&self, context: &mut Context<'_>) -> Poll<io::Result<usize>> {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        loop {
            let reserved = state
                .reserved
                .as_ref()
                .map_or(0, OwnedSemaphorePermit::num_permits);
            let ceiling = self.free + reserved;
            if state.received < ceiling {
                return Poll::Ready(Ok(ceiling - state.received));
            }
            if ceiling >= state.limit {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "message exceeds the connection's limit",
                )));
            }
            let wanted = BUDGET_CHUNK.min(state.limit - ceiling) as u32;
            let permit = if let Some((acquire, deadline)) = state.waiting.as_mut() {
                match acquire.as_mut().poll(context) {
                    Poll::Ready(result) => {
                        state.waiting = None;
                        result.map_err(|_| io::Error::other("inbound byte budget closed"))?
                    }
                    Poll::Pending => {
                        ready!(deadline.as_mut().poll(context));
                        state.waiting = None;
                        return Poll::Ready(Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "relay inbound byte budget exhausted",
                        )));
                    }
                }
            } else if let Ok(permit) = self.shared.clone().try_acquire_many_owned(wanted) {
                permit
            } else {
                let acquire = self.shared.clone().acquire_many_owned(wanted);
                state.waiting = Some((Box::pin(acquire), Box::pin(sleep(BUDGET_WAIT))));
                continue;
            };
            match state.reserved.as_mut() {
                Some(reserved) => reserved.merge(permit),
                None => state.reserved = Some(permit),
            }
        }
    }

    fn record(&self, bytes: usize) {
        self.state.lock().unwrap().received += bytes;
    }
}

pub(super) struct LimitedRead<S> {
    inner: S,
    budget: Arc<InboundBudget>,
    activity: Arc<Activity>,
}

impl<S> LimitedRead<S> {
    pub(super) fn new(inner: S, budget: Arc<InboundBudget>, activity: Arc<Activity>) -> Self {
        Self {
            inner,
            budget,
            activity,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for LimitedRead<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let allowance = ready!(this.budget.poll_allowance(context))?;
        let mut limited =
            ReadBuf::new(buffer.initialize_unfilled_to(allowance.min(buffer.remaining())));
        let result = Pin::new(&mut this.inner).poll_read(context, &mut limited);
        let read = limited.filled().len();
        buffer.advance(read);
        this.budget.record(read);
        if read > 0 {
            this.activity.read.mark();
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
        let this = self.get_mut();
        let written = ready!(Pin::new(&mut this.inner).poll_write(context, bytes))?;
        if written > 0 {
            this.activity.written.mark();
        }
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests;
