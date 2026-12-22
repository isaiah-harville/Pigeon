// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn register_push_requires_authentication() {
    let st = state(3600, 100);
    let reply = register_push(&st.push, &st.source, None, false, "aabbccdd".into());
    assert!(matches!(reply, ServerMsg::Error { .. }));
}

#[test]
fn register_push_rejected_when_no_gateway() {
    let st = state(3600, 100);
    match register_push(
        &st.push,
        &st.source,
        Some(&addr(1)),
        false,
        "aabbccdd".into(),
    ) {
        ServerMsg::Error { message, .. } => assert_eq!(message, "push not supported"),
        other => panic!("expected an Error reply, got {other:?}"),
    }
}

#[test]
fn invite_mailbox_cannot_register_a_device_token() {
    let st = state(3600, 100);
    match register_push(
        &st.push,
        &st.source,
        Some(&addr(1)),
        true,
        "aabbccdd".into(),
    ) {
        ServerMsg::Error { message, .. } => assert_eq!(message, "invite push not supported"),
        other => panic!("expected an Error reply, got {other:?}"),
    }
}

#[test]
fn unregister_push_acknowledges_every_repeat_even_without_a_gateway() {
    let st = state(3600, 100);
    for _ in 0..2 {
        match unregister_push(&st.push, Some(&addr(1)), false, "aabbccdd") {
            ServerMsg::Ok { detail } => assert_eq!(detail, PUSH_UNREGISTERED),
            other => panic!("expected an Ok reply, got {other:?}"),
        }
    }
}

#[test]
fn unregister_push_requires_a_pairwise_authenticated_mailbox() {
    let st = state(3600, 100);
    let reply = unregister_push(&st.push, None, false, "aabbccdd");
    assert!(matches!(reply, ServerMsg::Error { .. }));
    let reply = unregister_push(&st.push, Some(&addr(1)), true, "aabbccdd");
    assert!(matches!(reply, ServerMsg::Error { .. }));
}

#[tokio::test(start_paused = true)]
async fn a_third_reader_replaces_the_oldest() {
    let st = state(3600, 100);
    let mut readers: Vec<_> = (1..=3)
        .map(|conn_id| read_mailbox(&st, &addr(1), conn_id))
        .collect();
    assert_eq!(subscriber_count(&st, &addr(1)), 2);
    publish(&st, addr(1), "b25l".into());
    assert_eq!(readers[0].next().await, None);
    assert_eq!(received(&mut readers[1]).await, ["b25l"]);
    assert_eq!(received(&mut readers[2]).await, ["b25l"]);
}

#[tokio::test]
async fn remove_subscriber_removes_by_conn_id() {
    let st = state(3600, 100);
    let _first = read_mailbox(&st, &addr(1), 1);
    let _second = read_mailbox(&st, &addr(1), 2);
    st.mailbox.remove_subscriber(&addr(1), 1);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
}

#[tokio::test(start_paused = true)]
async fn a_removed_subscription_gets_no_more_mail() {
    let st = state(3600, 100);
    let mut reader = read_mailbox(&st, &addr(1), 7);
    st.mailbox.remove_subscriber(&addr(1), 7);
    publish(&st, addr(1), "b25l".into());
    assert!(received(&mut reader).await.is_empty());
}

#[tokio::test]
async fn re_authenticating_the_same_mailbox_keeps_one_subscription() {
    let st = state(3600, 100);
    let _first = read_mailbox(&st, &addr(1), 7);
    let _second = read_mailbox(&st, &addr(1), 7);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
}

#[tokio::test]
async fn a_disconnected_subscriber_is_dropped() {
    let st = state(3600, usize::MAX);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    reader.disconnect();
    publish(&st, addr(1), "b25l".into());
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
}
