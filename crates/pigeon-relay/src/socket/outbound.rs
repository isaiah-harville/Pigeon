// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Bounds how many bytes the relay holds for clients that have not read them.
//!
//! A frame waits in its socket's queue until the writer has handed it to the
//! network. A frame up to `SMALL_FRAME_BYTES` costs only its place in the
//! queue. A larger one reserves its bytes from the socket's own
//! `SOCKET_BYTES`, enough for one largest mailbox envelope. A frame larger
//! than that, which only a group page, a Welcome, or a blob reaches, waits
//! until it is the only large frame queued and reserves all its bytes from
//! the relay-wide budget, of which one source address may hold a share.
//!
//! `send` waits for room, so whoever feeds a socket stops while its client
//! does not read: a request loop reads no further request, and mailbox
//! delivery leaves the rest in the store.

use std::sync::Arc;

use serde::Serialize;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::time::{Duration, timeout};
use tokio_tungstenite::tungstenite::Message;

use crate::limits::MAX_MAILBOX_FRAME_BYTES;

pub(super) const QUEUED_FRAMES: usize = 256;
pub const SMALL_FRAME_BYTES: usize = 1024;
const SOCKET_BYTES: usize = MAX_MAILBOX_FRAME_BYTES;

/// How long a frame waits for the shared budget before its socket closes and
/// the client retries on a new one.
const SHARED_WAIT: Duration = Duration::from_secs(60);

/// The outbound bytes all sockets share, and the part this source may hold.
#[derive(Clone)]
pub struct SharedBudget {
    pub source: Arc<Semaphore>,
    pub relay: Arc<Semaphore>,
}

/// The socket closed, or could not get room in time and must close.
#[derive(Debug, PartialEq, Eq)]
pub struct Closed;

/// Room for one frame, held until the frame is written.
#[derive(Default)]
pub struct Room(Vec<OwnedSemaphorePermit>);

impl Room {
    fn shrink(&mut self, bytes: usize) {
        if bytes <= SOCKET_BYTES {
            self.0.truncate(1);
        }
        for permit in &mut self.0 {
            let excess = permit.num_permits().saturating_sub(bytes);
            drop(permit.split(excess));
        }
        if bytes <= SMALL_FRAME_BYTES {
            self.0.clear();
        }
    }
}

struct Queued {
    frame: Message,
    room: Room,
}

/// The sending side of a socket. Every clone feeds the same queue.
#[derive(Clone)]
pub struct Outbox {
    queue: mpsc::Sender<Queued>,
    socket: Arc<Semaphore>,
    shared: SharedBudget,
    closing: Arc<Notify>,
}

/// The writer's side. Dropping it fails every waiting and later `send`.
pub(super) struct Outbound {
    queue: mpsc::Receiver<Queued>,
    socket: Arc<Semaphore>,
    closing: Arc<Notify>,
}

pub(super) fn channel(shared: SharedBudget) -> (Outbox, Outbound) {
    let (sender, receiver) = mpsc::channel(QUEUED_FRAMES);
    let socket = Arc::new(Semaphore::new(SOCKET_BYTES));
    let closing = Arc::new(Notify::new());
    (
        Outbox {
            queue: sender,
            socket: socket.clone(),
            shared,
            closing: closing.clone(),
        },
        Outbound {
            queue: receiver,
            socket,
            closing,
        },
    )
}

impl Outbox {
    /// Waits for room for a frame of up to `bytes`. Reserving the most a reply
    /// can take before building it keeps the reply itself inside the budget.
    pub async fn reserve(&self, bytes: usize) -> Result<Room, Closed> {
        if bytes <= SMALL_FRAME_BYTES {
            return Ok(Room::default());
        }
        let mut permits = vec![acquire(&self.socket, bytes.min(SOCKET_BYTES)).await?];
        if bytes > SOCKET_BYTES {
            let shared = async {
                permits.push(acquire(&self.shared.source, bytes).await?);
                permits.push(acquire(&self.shared.relay, bytes).await?);
                Ok(())
            };
            timeout(SHARED_WAIT, shared).await.map_err(|_| Closed)??;
        }
        Ok(Room(permits))
    }

    pub async fn send(&self, message: &impl Serialize) -> Result<(), Closed> {
        let frame = text(message)?;
        let room = self.reserve(frame.len()).await?;
        self.queue(room, frame).await
    }

    /// Sends a message built after reserving `room`, and gives back what it
    /// did not need.
    pub async fn send_in(&self, room: Room, message: &impl Serialize) -> Result<(), Closed> {
        self.queue(room, text(message)?).await
    }

    pub async fn send_bytes_in(&self, room: Room, bytes: Vec<u8>) -> Result<(), Closed> {
        self.queue(room, Message::Binary(bytes)).await
    }

    async fn queue(&self, mut room: Room, frame: Message) -> Result<(), Closed> {
        room.shrink(frame.len());
        let queued = Queued { frame, room };
        self.queue.send(queued).await.map_err(|_| Closed)
    }

    /// Queues a message only if there is room now, and says whether the socket
    /// is still open. For messages a client can miss.
    pub fn offer(&self, message: &impl Serialize) -> bool {
        if let Ok(frame) = text(message) {
            if let Some(room) = self.try_reserve(frame.len()) {
                let _ = self.queue.try_send(Queued { frame, room });
            }
        }
        !self.is_closed()
    }

    fn try_reserve(&self, bytes: usize) -> Option<Room> {
        let mut permits = Vec::new();
        if bytes > SMALL_FRAME_BYTES {
            permits.push(try_acquire(&self.socket, bytes.min(SOCKET_BYTES))?);
        }
        if bytes > SOCKET_BYTES {
            permits.push(try_acquire(&self.shared.source, bytes)?);
            permits.push(try_acquire(&self.shared.relay, bytes)?);
        }
        Some(Room(permits))
    }

    pub fn is_closed(&self) -> bool {
        self.queue.is_closed()
    }

    pub async fn closed(&self) {
        self.queue.closed().await;
    }

    /// Ends the connection without sending what is still queued.
    pub fn close(&self) {
        self.closing.notify_one();
    }
}

impl Outbound {
    /// The next frame to write and the room it holds, or `None` once the
    /// socket should close.
    pub(super) async fn next(&mut self) -> Option<(Message, Room)> {
        tokio::select! {
            biased;
            () = self.closing.notified() => None,
            queued = self.queue.recv() => queued.map(|queued| (queued.frame, queued.room)),
        }
    }

    pub(super) async fn closing(&self) {
        self.closing.notified().await;
    }
}

impl Drop for Outbound {
    fn drop(&mut self) {
        self.socket.close();
    }
}

fn text(message: &impl Serialize) -> Result<Message, Closed> {
    serde_json::to_string(message)
        .map(Message::Text)
        .map_err(|_| Closed)
}

async fn acquire(budget: &Arc<Semaphore>, bytes: usize) -> Result<OwnedSemaphorePermit, Closed> {
    let bytes = u32::try_from(bytes).map_err(|_| Closed)?;
    budget
        .clone()
        .acquire_many_owned(bytes)
        .await
        .map_err(|_| Closed)
}

fn try_acquire(budget: &Arc<Semaphore>, bytes: usize) -> Option<OwnedSemaphorePermit> {
    budget
        .clone()
        .try_acquire_many_owned(u32::try_from(bytes).ok()?)
        .ok()
}

#[cfg(test)]
pub(crate) mod tests;
