// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn publish_receipt_echoes_request_id_after_storage() {
    let state = state(60, 10);
    let reply = publish_as(
        &state,
        addr(1),
        "ciphertext".into(),
        Some("request-42".into()),
    );
    assert!(
        matches!(reply, ServerMsg::Published { request_id: Some(value), .. } if value == "request-42")
    );
}

#[test]
fn publish_error_echoes_valid_request_id_without_storing() {
    let state = state(60, 10);
    let refuse = |recipient: String, request_id: String| match publish_as(
        &state,
        recipient,
        "ciphertext".into(),
        Some(request_id),
    ) {
        ServerMsg::Error { request_id, .. } => request_id,
        other => panic!("expected an Error reply, got {other:?}"),
    };
    assert_eq!(
        refuse("bad".into(), "request-43".into()).as_deref(),
        Some("request-43")
    );
    assert_eq!(refuse(addr(1), "x".repeat(129)), None);
    assert_eq!(mailbox_count(&state), 0);
}

#[test]
fn publish_rejects_invalid_recipient() {
    let st = state(3600, 100);
    let reply = publish(&st, "nothex".into(), "Y2lwaGVy".into());
    assert!(matches!(reply, ServerMsg::Error { .. }));
    assert_eq!(mailbox_count(&st), 0);
}

#[test]
fn publish_rejects_empty_and_oversized_ciphertext() {
    let st = state(3600, 100);
    for ciphertext in [String::new(), "a".repeat(MAX_CIPHERTEXT_LEN + 1)] {
        let reply = publish(&st, addr(1), ciphertext);
        assert!(matches!(reply, ServerMsg::Error { .. }));
    }
    assert_eq!(queue_len(&st, &addr(1)), 0);
}

#[test]
fn publish_is_addressed_to_one_mailbox() {
    let st = state(3600, 100);
    let reply = publish(&st, addr(1), "Y2lwaGVy".into());
    assert!(matches!(reply, ServerMsg::Published { .. }));
    assert_eq!(queue_len(&st, &addr(1)), 1);
    assert_eq!(queue_len(&st, &addr(2)), 0);
}

#[tokio::test(start_paused = true)]
async fn a_reader_gets_stored_mail_then_live_mail_and_both_stay_queued() {
    let st = state(3600, 100);
    publish(&st, addr(1), "b25l".into());
    publish(&st, addr(1), "dHdv".into());
    let mut reader = read_mailbox(&st, &addr(1), 7);
    assert_eq!(received(&mut reader).await, ["b25l", "dHdv"]);
    publish(&st, addr(1), "bGl2ZQ==".into());
    assert_eq!(received(&mut reader).await, ["bGl2ZQ=="]);
    assert_eq!(queue_len(&st, &addr(1)), 3);
}

#[tokio::test(start_paused = true)]
async fn mail_that_arrives_while_a_reader_is_behind_is_delivered_in_order() {
    let st = state(3600, usize::MAX);
    for index in 0..300 {
        publish(&st, addr(1), format!("{index}"));
    }
    let mut reader = read_mailbox(&st, &addr(1), 1);
    tokio::time::sleep(Duration::from_secs(1)).await;
    for index in 300..900 {
        publish(&st, addr(1), format!("{index}"));
    }
    let expected: Vec<String> = (0..900).map(|index| index.to_string()).collect();
    assert_eq!(received(&mut reader).await, expected);
}

#[tokio::test(start_paused = true)]
async fn mail_acked_before_its_turn_is_not_delivered() {
    let st = state(3600, usize::MAX);
    let mut ids = Vec::new();
    for index in 0..400 {
        if let ServerMsg::Published { id, .. } = publish(&st, addr(1), format!("{index}")) {
            ids.push(id);
        }
    }
    let mut reader = read_mailbox(&st, &addr(1), 1);
    tokio::time::sleep(Duration::from_secs(1)).await;
    st.mailbox.ack(&addr(1), &ids[399]);
    assert_eq!(received(&mut reader).await.len(), 399);
}

#[test]
fn ack_deletes_only_the_named_envelope() {
    let st = state(3600, 100);
    let ServerMsg::Published { id, .. } = publish(&st, addr(1), "b25l".into()) else {
        panic!("expected a Published reply")
    };
    publish(&st, addr(1), "dHdv".into());
    st.mailbox.ack(&addr(1), &id);
    assert_eq!(queue_len(&st, &addr(1)), 1);
    st.mailbox.ack(&addr(1), "deadbeef");
    assert_eq!(queue_len(&st, &addr(1)), 1);
}

#[test]
fn max_queue_drops_oldest() {
    let st = state(3600, 2);
    for i in 0..5 {
        publish(&st, addr(1), format!("e{i}"));
    }
    assert_eq!(queue_len(&st, &addr(1)), 2);
}

#[test]
fn expire_drops_old_envelopes_and_reclaims_empty_mailboxes() {
    let st = state(3600, 100);
    publish(&st, addr(1), "b25l".into());
    st.mailbox.expire(crate::clock::now() + 1);
    assert_eq!(mailbox_count(&st), 0);
    assert_eq!(total_bytes(&st), 0);
}

#[test]
fn deposits_to_a_new_mailbox_are_refused_at_the_mailbox_cap() {
    let st = bounded_state(3600, 100, 2, usize::MAX);
    publish(&st, addr(1), "b25l".into());
    publish(&st, addr(2), "b25l".into());

    let refused = publish(&st, addr(3), "b25l".into());
    assert!(matches!(refused, ServerMsg::Error { .. }));
    assert_eq!(mailbox_count(&st), 2);
    assert_eq!(queue_len(&st, &addr(3)), 0);

    publish(&st, addr(1), "dHdv".into());
    assert_eq!(queue_len(&st, &addr(1)), 2);
}

#[test]
fn the_global_byte_ceiling_evicts_from_the_largest_mailbox() {
    let st = bounded_state(3600, 100, 100, 40);

    publish(&st, addr(1), "b25l".into());
    for _ in 0..20 {
        publish(&st, addr(2), "Zmxvb2Q=".into());
    }

    assert!(total_bytes(&st) <= 40);
    assert_eq!(queue_len(&st, &addr(1)), 1);
    assert!(queue_len(&st, &addr(2)) < 20);
}

#[test]
fn byte_accounting_tracks_deposits_acks_and_expiry() {
    let st = state(3600, 100);
    publish(&st, addr(1), "b25l".into());
    publish(&st, addr(1), "dHdvdHdv".into());
    assert_eq!(total_bytes(&st), 12);

    let first = state_first_id(&st, &addr(1));
    st.mailbox.ack(&addr(1), &first);
    assert_eq!(total_bytes(&st), 8);

    st.mailbox.expire(crate::clock::now() + 1);
    assert_eq!(total_bytes(&st), 0);
}
