// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use serde_json::Value;

use super::*;
use crate::limits::MAX_GROUP_FRAME_BYTES;

/// A socket with no network: `read` takes what the writer would send next.
pub(crate) struct TestSocket(Option<Outbound>);

impl TestSocket {
    /// The next queued frame, or `None` if none is waiting.
    pub(crate) fn read(&mut self) -> Option<Value> {
        let queued = self.0.as_mut()?.queue.try_recv().ok()?;
        serde_json::from_slice(&queued.frame.into_data()).ok()
    }

    pub(crate) async fn next(&mut self) -> Option<Value> {
        let (frame, _room) = self.0.as_mut()?.next().await?;
        serde_json::from_slice(&frame.into_data()).ok()
    }

    pub(crate) fn disconnect(&mut self) {
        self.0 = None;
    }
}

fn shared(source: usize, relay: usize) -> SharedBudget {
    SharedBudget {
        source: Arc::new(Semaphore::new(source)),
        relay: Arc::new(Semaphore::new(relay)),
    }
}

pub(crate) fn socket() -> (Outbox, TestSocket) {
    socket_in(shared(MAX_GROUP_FRAME_BYTES, MAX_GROUP_FRAME_BYTES))
}

fn socket_in(budget: SharedBudget) -> (Outbox, TestSocket) {
    let (outbox, outbound) = channel(budget);
    (outbox, TestSocket(Some(outbound)))
}

/// A JSON string whose frame is exactly `bytes` long.
fn message(bytes: usize) -> String {
    "a".repeat(bytes - 2)
}

async fn waits(send: impl std::future::Future<Output = Result<(), Closed>>) -> bool {
    timeout(Duration::from_secs(1), send).await.is_err()
}

#[tokio::test(start_paused = true)]
async fn a_socket_queues_one_largest_envelope_until_it_is_read() {
    let (outbox, mut client) = socket();
    outbox.send(&message(SOCKET_BYTES)).await.unwrap();
    assert!(waits(outbox.send(&message(SMALL_FRAME_BYTES + 1))).await);
    assert!(client.read().is_some());
    outbox.send(&message(SMALL_FRAME_BYTES + 1)).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_small_frame_passes_while_large_ones_wait() {
    let (outbox, mut client) = socket();
    outbox.send(&message(MAX_GROUP_FRAME_BYTES)).await.unwrap();
    assert!(outbox.offer(&"wake"));
    client.read().unwrap();
    assert_eq!(client.read().unwrap(), "wake");
}

#[tokio::test(start_paused = true)]
async fn small_frames_are_bounded_by_count() {
    let (outbox, mut client) = socket();
    for _ in 0..QUEUED_FRAMES {
        outbox.send(&"wake").await.unwrap();
    }
    assert!(waits(outbox.send(&"wake")).await);
    assert!(outbox.offer(&"skipped"));
    for _ in 0..QUEUED_FRAMES {
        assert_eq!(client.read().unwrap(), "wake");
    }
    assert!(client.read().is_none());
}

#[tokio::test(start_paused = true)]
async fn one_source_cannot_hold_the_whole_relay_budget() {
    let frame = 2 * SOCKET_BYTES;
    let relay = shared(frame, 2 * frame);
    let (first, _unread) = socket_in(relay.clone());
    first.send(&message(frame)).await.unwrap();
    let (second, _idle) = socket_in(relay.clone());
    assert!(waits(second.send(&message(frame))).await);

    let elsewhere = SharedBudget {
        source: Arc::new(Semaphore::new(frame)),
        relay: relay.relay.clone(),
    };
    let (other, _client) = socket_in(elsewhere);
    other.send(&message(frame)).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_reservation_gives_back_what_its_reply_did_not_need() {
    let budget = shared(MAX_GROUP_FRAME_BYTES, MAX_GROUP_FRAME_BYTES);
    let (outbox, mut client) = socket_in(budget.clone());
    let room = outbox.reserve(MAX_GROUP_FRAME_BYTES).await.unwrap();
    assert_eq!(budget.relay.available_permits(), 0);
    let bytes = SOCKET_BYTES + 10;
    outbox.send_in(room, &message(bytes)).await.unwrap();
    assert_eq!(
        budget.relay.available_permits(),
        MAX_GROUP_FRAME_BYTES - bytes
    );
    client.read().unwrap();
    assert_eq!(budget.relay.available_permits(), MAX_GROUP_FRAME_BYTES);

    let room = outbox.reserve(MAX_GROUP_FRAME_BYTES).await.unwrap();
    outbox.send_in(room, &"empty").await.unwrap();
    assert_eq!(budget.relay.available_permits(), MAX_GROUP_FRAME_BYTES);
    assert_eq!(outbox.socket.available_permits(), SOCKET_BYTES);
}

#[tokio::test(start_paused = true)]
async fn a_frame_that_cannot_get_shared_room_in_time_closes_its_socket() {
    let frame = SOCKET_BYTES + 1;
    let budget = shared(frame, frame);
    let (first, _unread) = socket_in(budget.clone());
    first.send(&message(frame)).await.unwrap();
    let (second, _idle) = socket_in(budget);
    assert_eq!(second.send(&message(frame)).await, Err(Closed));
}

#[tokio::test(start_paused = true)]
async fn a_waiting_send_ends_when_its_socket_does() {
    let (outbox, mut client) = socket();
    outbox.send(&message(SOCKET_BYTES)).await.unwrap();
    let next = message(SOCKET_BYTES);
    let send = outbox.send(&next);
    let disconnect = async {
        tokio::time::sleep(Duration::from_millis(1)).await;
        client.disconnect();
    };
    let (sent, ()) = tokio::join!(send, disconnect);
    assert_eq!(sent, Err(Closed));
    assert!(!outbox.offer(&"late"));
}

#[tokio::test]
async fn closing_drops_what_is_still_queued() {
    let (outbox, mut client) = socket();
    outbox.send(&"queued").await.unwrap();
    outbox.close();
    assert_eq!(client.next().await, None);
}
