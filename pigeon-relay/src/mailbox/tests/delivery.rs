// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn publish_receipt_echoes_request_id_after_storage() {
    let state = state(60, 10);
    let (tx, mut rx) = mpsc::channel(4);
    state.mailbox.publish(
        &state.message_ids,
        &state.push,
        &tx,
        Publication {
            recipient: "aa".repeat(32),
            ciphertext: "ciphertext".into(),
            request_id: Some("request-42".into()),
            delivery: None,
        },
    );
    assert!(
        matches!(rx.try_recv().unwrap(), ServerMsg::Published { request_id: Some(value), .. } if value == "request-42")
    );
}

#[test]
fn publish_error_echoes_valid_request_id_without_storing() {
    let state = state(60, 10);
    let (tx, mut rx) = mpsc::channel(4);
    state.mailbox.publish(
        &state.message_ids,
        &state.push,
        &tx,
        Publication {
            recipient: "bad".into(),
            ciphertext: "ciphertext".into(),
            request_id: Some("request-43".into()),
            delivery: None,
        },
    );
    assert!(
        matches!(rx.try_recv().unwrap(), ServerMsg::Error { request_id: Some(value), .. } if value == "request-43")
    );
    state.mailbox.publish(
        &state.message_ids,
        &state.push,
        &tx,
        Publication {
            recipient: "aa".repeat(32),
            ciphertext: "ciphertext".into(),
            request_id: Some("x".repeat(129)),
            delivery: None,
        },
    );
    assert!(matches!(
        rx.try_recv().unwrap(),
        ServerMsg::Error {
            request_id: None,
            ..
        }
    ));
    assert!(state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(&"aa".repeat(32))
        .is_none());
}

#[test]
fn publish_rejects_invalid_recipient() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    publish(&st, &tx, "nothex".into(), "Y2lwaGVy".into());
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
    assert_eq!(st.mailbox.store.lock().unwrap().len(), 0);
}

#[test]
fn publish_rejects_empty_and_oversized_ciphertext() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    publish(&st, &tx, addr(1), String::new());
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
    publish(&st, &tx, addr(1), "a".repeat(MAX_CIPHERTEXT_LEN + 1));
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
    assert_eq!(queue_len(&st, &addr(1)), 0);
}

#[test]
fn publish_is_addressed_to_one_mailbox() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    publish(&st, &tx, addr(1), "Y2lwaGVy".into());
    assert!(matches!(
        rx.try_recv().unwrap(),
        ServerMsg::Published { .. }
    ));
    assert_eq!(queue_len(&st, &addr(1)), 1);
    assert_eq!(queue_len(&st, &addr(2)), 0);
}

#[test]
fn publish_fans_out_live_and_still_queues() {
    let st = state(3600, 100);
    let (ptx, _prx) = channel();
    let (stx, mut srx) = channel();
    st.mailbox.register_subscriber(&addr(1), 7, stx, false);
    publish(&st, &ptx, addr(1), "Y2lwaGVy".into());
    assert!(matches!(
        srx.try_recv().unwrap(),
        ServerMsg::Envelope { .. }
    ));
    assert_eq!(queue_len(&st, &addr(1)), 1);
}

#[tokio::test]
async fn flush_queue_replays_everything_stored() {
    let st = state(3600, 100);
    let (ptx, _prx) = channel();
    publish(&st, &ptx, addr(1), "b25l".into());
    publish(&st, &ptx, addr(1), "dHdv".into());
    let (ftx, mut frx) = channel();
    st.mailbox.flush_queue(&addr(1), &ftx).await;
    let mut count = 0;
    while let Ok(ServerMsg::Envelope { .. }) = frx.try_recv() {
        count += 1;
    }
    assert_eq!(count, 2);
}

#[tokio::test]
async fn flush_queue_delivers_a_backlog_larger_than_the_channel() {
    let backlog = SUBSCRIBER_CHANNEL_CAPACITY * 3;
    let st = state(3600, backlog);
    let (ptx, _prx) = mpsc::channel(backlog * 2);
    for index in 0..backlog {
        publish(&st, &ptx, addr(1), B64.encode(index.to_be_bytes()));
    }
    let (ftx, mut frx) = channel();
    let reader = async {
        let mut ids = std::collections::HashSet::new();
        while let Some(message) = frx.recv().await {
            if let ServerMsg::Envelope { id, .. } = message {
                ids.insert(id);
            }
        }
        ids
    };
    let flush = async move {
        st.mailbox.flush_queue(&addr(1), &ftx).await;
    };
    let ((), ids) = tokio::join!(flush, reader);
    assert_eq!(ids.len(), backlog);
}

#[tokio::test]
async fn flush_queue_stops_when_the_reader_disconnects() {
    let st = state(3600, 600);
    let (ptx, _prx) = mpsc::channel(1200);
    for index in 0..600_usize {
        publish(&st, &ptx, addr(1), B64.encode(index.to_be_bytes()));
    }
    let (ftx, frx) = channel();
    drop(frx);
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        st.mailbox.flush_queue(&addr(1), &ftx),
    )
    .await
    .expect("flush must not hang on a closed reader");
}

#[test]
fn ack_deletes_only_the_named_envelope() {
    let st = state(3600, 100);
    let (ptx, mut prx) = channel();
    publish(&st, &ptx, addr(1), "b25l".into());
    publish(&st, &ptx, addr(1), "dHdv".into());
    let id = match prx.try_recv().unwrap() {
        ServerMsg::Published { id, .. } => id,
        _ => panic!("expected a Published reply"),
    };
    st.mailbox.ack(&addr(1), &id);
    assert_eq!(queue_len(&st, &addr(1)), 1);
    st.mailbox.ack(&addr(1), "deadbeef");
    assert_eq!(queue_len(&st, &addr(1)), 1);
}

#[test]
fn max_queue_drops_oldest() {
    let st = state(3600, 2);
    let (tx, _rx) = channel();
    for i in 0..5 {
        publish(&st, &tx, addr(1), format!("e{i}"));
    }
    assert_eq!(queue_len(&st, &addr(1)), 2);
}

#[test]
fn expire_drops_old_envelopes_and_reclaims_empty_mailboxes() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    publish(&st, &tx, addr(1), "b25l".into());
    st.mailbox.expire(crate::clock::now() + 1);
    assert_eq!(mailbox_count(&st), 0);
    assert_eq!(total_bytes(&st), 0);
}

#[test]
fn deposits_to_a_new_mailbox_are_refused_at_the_mailbox_cap() {
    let st = bounded_state(3600, 100, 2, usize::MAX);
    let (tx, mut rx) = channel();
    publish(&st, &tx, addr(1), "b25l".into());
    publish(&st, &tx, addr(2), "b25l".into());
    while rx.try_recv().is_ok() {}

    publish(&st, &tx, addr(3), "b25l".into());
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
    assert_eq!(mailbox_count(&st), 2);
    assert_eq!(queue_len(&st, &addr(3)), 0);

    publish(&st, &tx, addr(1), "dHdv".into());
    assert_eq!(queue_len(&st, &addr(1)), 2);
}

#[test]
fn the_global_byte_ceiling_evicts_from_the_largest_mailbox() {
    let st = bounded_state(3600, 100, 100, 40);
    let (tx, _rx) = channel();

    publish(&st, &tx, addr(1), "b25l".into());
    for _ in 0..20 {
        publish(&st, &tx, addr(2), "Zmxvb2Q=".into());
    }

    assert!(total_bytes(&st) <= 40);
    assert_eq!(queue_len(&st, &addr(1)), 1);
    assert!(queue_len(&st, &addr(2)) < 20);
}

#[test]
fn byte_accounting_tracks_deposits_acks_and_expiry() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    publish(&st, &tx, addr(1), "b25l".into());
    publish(&st, &tx, addr(1), "dHdvdHdv".into());
    assert_eq!(total_bytes(&st), 12);

    let first = state_first_id(&st, &addr(1));
    st.mailbox.ack(&addr(1), &first);
    assert_eq!(total_bytes(&st), 8);

    st.mailbox.expire(crate::clock::now() + 1);
    assert_eq!(total_bytes(&st), 0);
}
