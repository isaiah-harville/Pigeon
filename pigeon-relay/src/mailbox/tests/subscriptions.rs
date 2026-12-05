// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn publish_prunes_dead_subscribers() {
    let st = state(3600, 100);
    let (ptx, _prx) = channel();
    let (stx, srx) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, stx, false);
    drop(srx);
    publish(&st, &ptx, addr(1), "b25l".into());
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
}

#[test]
fn register_push_requires_authentication() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    register_push(&st.push, &tx, None, false, "aabbccdd".into());
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
}

#[test]
fn register_push_rejected_when_no_gateway() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    register_push(&st.push, &tx, Some(&addr(1)), false, "aabbccdd".into());
    match rx.try_recv().unwrap() {
        ServerMsg::Error { message, .. } => assert_eq!(message, "push not supported"),
        other => panic!("expected an Error reply, got {other:?}"),
    }
}

#[test]
fn invite_mailbox_cannot_register_a_device_token() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    register_push(&st.push, &tx, Some(&addr(1)), true, "aabbccdd".into());
    match rx.try_recv().unwrap() {
        ServerMsg::Error { message, .. } => assert_eq!(message, "invite push not supported"),
        other => panic!("expected an Error reply, got {other:?}"),
    }
}

#[test]
fn unregister_push_acknowledges_every_repeat_even_without_a_gateway() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    for _ in 0..2 {
        unregister_push(&st.push, &tx, Some(&addr(1)), false, "aabbccdd");
        match rx.try_recv().unwrap() {
            ServerMsg::Ok { detail } => assert_eq!(detail, PUSH_UNREGISTERED),
            other => panic!("expected an Ok reply, got {other:?}"),
        }
    }
}

#[test]
fn unregister_push_requires_a_pairwise_authenticated_mailbox() {
    let st = state(3600, 100);
    let (tx, mut rx) = channel();
    unregister_push(&st.push, &tx, None, false, "aabbccdd");
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
    unregister_push(&st.push, &tx, Some(&addr(1)), true, "aabbccdd");
    assert!(matches!(rx.try_recv().unwrap(), ServerMsg::Error { .. }));
}

#[test]
fn pairwise_mailbox_limits_concurrent_backlog_readers() {
    let st = state(3600, 100);
    let address = addr(1);
    let (first, _first_rx) = channel();
    let (second, _second_rx) = channel();
    let (third, _third_rx) = channel();
    assert!(st.mailbox.register_subscriber(&address, 1, first, false));
    assert!(st.mailbox.register_subscriber(&address, 2, second, false));
    assert!(!st
        .mailbox
        .register_subscriber(&address, 3, third.clone(), false));
    st.mailbox.remove_subscriber(&address, 1);
    assert!(st.mailbox.register_subscriber(&address, 3, third, false));
}

#[test]
fn remove_subscriber_removes_by_conn_id() {
    let st = state(3600, 100);
    let (s1, _r1) = channel();
    let (s2, _r2) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, s1, false);
    st.mailbox.register_subscriber(&addr(1), 2, s2, false);
    st.mailbox.remove_subscriber(&addr(1), 1);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
}

#[test]
fn switching_mailbox_drops_the_previous_subscription() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    st.mailbox
        .switch_subscription(None, &addr(1), 7, tx.clone(), false);
    st.mailbox
        .switch_subscription(Some(&addr(1)), &addr(2), 7, tx, false);
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
    assert_eq!(subscriber_count(&st, &addr(2)), 1);
}

#[test]
fn re_authenticating_the_same_mailbox_keeps_one_subscription() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    st.mailbox
        .switch_subscription(None, &addr(1), 7, tx.clone(), false);
    st.mailbox
        .switch_subscription(Some(&addr(1)), &addr(1), 7, tx, false);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
}

#[test]
fn a_backed_up_subscriber_is_kept_but_never_buffered_past_the_bound() {
    let st = state(3600, usize::MAX);
    let (publisher, _pub_rx) = channel();
    let (sub, mut sub_rx) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, sub, false);

    let burst = SUBSCRIBER_CHANNEL_CAPACITY + 10;
    for _ in 0..burst {
        publish(&st, &publisher, addr(1), "b25l".into());
    }

    assert_eq!(subscriber_count(&st, &addr(1)), 1);
    assert_eq!(queue_len(&st, &addr(1)), burst);

    let mut buffered = 0;
    while sub_rx.try_recv().is_ok() {
        buffered += 1;
    }
    assert_eq!(buffered, SUBSCRIBER_CHANNEL_CAPACITY);

    publish(&st, &publisher, addr(1), "bmV3".into());
    assert!(matches!(
        sub_rx.try_recv().unwrap(),
        ServerMsg::Envelope { .. }
    ));
}

#[test]
fn a_disconnected_subscriber_is_dropped() {
    let st = state(3600, usize::MAX);
    let (publisher, _pub_rx) = channel();
    let (sub, sub_rx) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, sub, false);
    drop(sub_rx);

    publish(&st, &publisher, addr(1), "b25l".into());
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
}
