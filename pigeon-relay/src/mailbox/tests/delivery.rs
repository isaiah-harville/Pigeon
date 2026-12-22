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

/// Fills the state from many sources until it refuses, checks that nothing
/// accepted was lost, and that the refused deposit is accepted on retry once
/// the owner takes one envelope.
fn refuses_then_accepts_on_retry(st: &mut TestState, mailbox: &str) {
    let mut deposit = || {
        st.source = source();
        publish(st, mailbox.into(), "ciphertxt!".into())
    };
    let mut accepted = Vec::new();
    while let ServerMsg::Published { id, .. } = deposit() {
        accepted.push(id);
    }
    assert!(refused(&deposit()));
    assert_eq!(queue_len(st, mailbox), accepted.len());
    assert_eq!(state_first_id(st, mailbox), accepted[0]);
    st.mailbox.ack(mailbox, &accepted[0]);
    st.source = source();
    let retried = publish(st, mailbox.into(), "ciphertxt!".into());
    assert!(!refused(&retried));
    assert_eq!(queue_len(st, mailbox), accepted.len());
}

#[test]
fn a_full_mailbox_refuses_new_mail_until_there_is_room() {
    let mut st = state(3600, 4);
    refuses_then_accepts_on_retry(&mut st, &addr(1));
    assert!(matches!(
        publish(&st, addr(2), "b25l".into()),
        ServerMsg::Published { .. }
    ));
}

#[test]
fn a_mailbox_refuses_mail_past_its_byte_limit() {
    let mut st = state(3600, 100);
    st.mailbox.config.max_mailbox_bytes = 40;
    refuses_then_accepts_on_retry(&mut st, &addr(1));
    assert_eq!(total_bytes(&st), 40);
}

#[test]
fn a_full_relay_refuses_new_mail_until_there_is_room() {
    let mut st = bounded_state(3600, 100, 100, 40);
    refuses_then_accepts_on_retry(&mut st, &addr(1));
    assert!(refused(&publish(&st, addr(2), "b25l".into())));
}

#[test]
fn one_source_cannot_fill_a_mailbox_and_is_accepted_again_once_it_is_drained() {
    let mut st = state(3600, 200);
    let deposit = |st: &TestState| publish(st, addr(1), "b25l".into());
    let mut accepted = Vec::new();
    while let ServerMsg::Published { id, .. } = deposit(&st) {
        accepted.push(id);
    }
    assert_eq!(accepted.len(), 103);
    let flooder = std::mem::replace(&mut st.source, source());
    assert!(!refused(&deposit(&st)));
    st.source = flooder;
    assert!(refused(&deposit(&st)));
    for id in &accepted {
        st.mailbox.ack(&addr(1), id);
    }
    assert!(!refused(&deposit(&st)));
}

#[test]
fn one_source_cannot_use_up_the_mailboxes_left_for_others() {
    let mut st = bounded_state(3600, 100, 200, usize::MAX);
    let numbered =
        |index: usize| hex::encode([[0_u8; 24].as_slice(), &index.to_be_bytes()].concat());
    let taken = (0..200)
        .take_while(|index| !refused(&publish(&st, numbered(*index), "b25l".into())))
        .count();
    assert_eq!(taken, 103);
    st.source = source();
    assert!(!refused(&publish(&st, numbered(500), "b25l".into())));
}

#[test]
fn readers_of_empty_mailboxes_do_not_use_up_the_mailbox_limit() {
    let st = bounded_state(3600, 100, 1, usize::MAX);
    let (outbox, _client) = socket();
    let _new_mail = st.mailbox.subscribe(&addr(1), 1, outbox, false);
    assert!(!refused(&publish(&st, addr(2), "b25l".into())));
}

#[test]
fn an_uppercase_address_names_the_same_mailbox() {
    let st = state(3600, 100);
    publish(&st, addr(0xab).to_uppercase(), "b25l".into());
    assert_eq!(queue_len(&st, &addr(0xab)), 1);
    assert_eq!(mailbox_count(&st), 1);
}

#[test]
fn envelope_ids_do_not_count_the_relays_mail() {
    let st = state(3600, 100);
    let ids: std::collections::HashSet<String> = (0..50)
        .map(|_| match publish(&st, addr(1), "b25l".into()) {
            ServerMsg::Published { id, .. } => id,
            other => panic!("expected a receipt, got {other:?}"),
        })
        .collect();
    assert_eq!(ids.len(), 50);
    assert!(ids.iter().all(|id| id.len() == 32));
    let zeros = ids.iter().filter(|id| id.starts_with("00000000")).count();
    assert_eq!(zeros, 0);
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
    let mut st = bounded_state(3600, 100, 2, usize::MAX);
    publish(&st, addr(1), "b25l".into());
    st.source = source();
    publish(&st, addr(2), "b25l".into());

    let refused = publish(&st, addr(3), "b25l".into());
    assert!(matches!(refused, ServerMsg::Error { .. }));
    assert_eq!(mailbox_count(&st), 2);
    assert_eq!(queue_len(&st, &addr(3)), 0);

    publish(&st, addr(1), "dHdv".into());
    assert_eq!(queue_len(&st, &addr(1)), 2);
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
