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
fn verify_ownership_accepts_valid_and_rejects_forgery() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let mailbox = hex::encode(sk.verifying_key().to_bytes());
    let nonce = [9u8; 32];
    let sig_b64 = B64.encode(sk.sign(&nonce).to_bytes());

    assert!(verify_ownership(&mailbox, &nonce, &sig_b64));
    assert!(!verify_ownership(&mailbox, &[0u8; 32], &sig_b64));
    let other = hex::encode(
        SigningKey::from_bytes(&[8u8; 32])
            .verifying_key()
            .to_bytes(),
    );
    assert!(!verify_ownership(&other, &nonce, &sig_b64));
    assert!(!verify_ownership(&mailbox, &nonce, "not base64!!"));
    assert!(!verify_ownership("xyz", &nonce, &sig_b64));
}

#[test]
fn publish_prunes_dead_subscribers() {
    let st = state(3600, 100);
    let (ptx, _prx) = channel();
    let (stx, srx) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, stx);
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
fn pairwise_mailbox_limits_concurrent_backlog_readers() {
    let st = state(3600, 100);
    let address = addr(1);
    let (first, _first_rx) = channel();
    let (second, _second_rx) = channel();
    let (third, _third_rx) = channel();
    assert!(st.mailbox.register_subscriber(&address, 1, first));
    assert!(st.mailbox.register_subscriber(&address, 2, second));
    assert!(!st.mailbox.register_subscriber(&address, 3, third.clone()));
    st.mailbox.remove_subscriber(&address, 1);
    assert!(st.mailbox.register_subscriber(&address, 3, third));
}

#[test]
fn remove_subscriber_removes_by_conn_id() {
    let st = state(3600, 100);
    let (s1, _r1) = channel();
    let (s2, _r2) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, s1);
    st.mailbox.register_subscriber(&addr(1), 2, s2);
    st.mailbox.remove_subscriber(&addr(1), 1);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
}

#[test]
fn switching_mailbox_drops_the_previous_subscription() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    st.mailbox.switch_subscription(None, &addr(1), 7, tx.clone());
    st.mailbox.switch_subscription(Some(&addr(1)), &addr(2), 7, tx);
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
    assert_eq!(subscriber_count(&st, &addr(2)), 1);
}

#[test]
fn re_authenticating_the_same_mailbox_keeps_one_subscription() {
    let st = state(3600, 100);
    let (tx, _rx) = channel();
    st.mailbox.switch_subscription(None, &addr(1), 7, tx.clone());
    st.mailbox.switch_subscription(Some(&addr(1)), &addr(1), 7, tx);
    assert_eq!(subscriber_count(&st, &addr(1)), 1);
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

#[test]
fn a_backed_up_subscriber_is_kept_but_never_buffered_past_the_bound() {
    let st = state(3600, usize::MAX);
    let (publisher, _pub_rx) = channel();
    let (sub, mut sub_rx) = channel();
    st.mailbox.register_subscriber(&addr(1), 1, sub);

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
    st.mailbox.register_subscriber(&addr(1), 1, sub);
    drop(sub_rx);

    publish(&st, &publisher, addr(1), "b25l".into());
    assert_eq!(subscriber_count(&st, &addr(1)), 0);
}

fn state_first_id(state: &TestState, mailbox: &str) -> String {
    state
        .mailbox
        .store
        .lock()
        .unwrap()
        .get(mailbox)
        .unwrap()
        .queue[0]
        .id
        .clone()
}

fn durable_state(dir: &std::path::Path, now: u64) -> (TestState, u64) {
    let (mailbox, first_id) = Service::durable(
        Config {
            ttl_secs: 3600,
            max_queue: 100,
            max_mailboxes: 100,
            max_total_bytes: usize::MAX,
        },
        crate::durable::MailboxJournal::open(dir).unwrap(),
        now,
    )
    .unwrap();
    (
        TestState {
            _directory: None,
            mailbox,
            message_ids: AtomicU64::new(first_id),
            push: Arc::new(PushRegistry::new(None, Duration::from_secs(30))),
        },
        first_id,
    )
}

#[tokio::test]
async fn published_envelopes_survive_a_restart_until_acked() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    let stored_id = {
        let (st, _) = durable_state(dir.path(), now);
        let (ptx, mut prx) = channel();
        publish(&st, &ptx, addr(1), "b25l".into());
        let Ok(ServerMsg::Published { id, .. }) = prx.try_recv() else {
            panic!("expected a publish receipt")
        };
        id
    };

    let (st, first_id) = durable_state(dir.path(), now);
    assert!(first_id > u64::from_str_radix(&stored_id, 16).unwrap());
    let (ftx, mut frx) = channel();
    st.mailbox.flush_queue(&addr(1), &ftx).await;
    let Ok(ServerMsg::Envelope { id, ciphertext, .. }) = frx.try_recv() else {
        panic!("stored envelope was lost across the restart")
    };
    assert_eq!((id.as_str(), ciphertext.as_str()), (stored_id.as_str(), "b25l"));

    st.mailbox.ack(&addr(1), &stored_id);
    drop(st);
    let (st, _) = durable_state(dir.path(), now);
    let (ftx, mut frx) = channel();
    st.mailbox.flush_queue(&addr(1), &ftx).await;
    assert!(frx.try_recv().is_err(), "an acked envelope came back after restart");
}

#[tokio::test]
async fn expired_envelopes_are_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    {
        let (st, _) = durable_state(dir.path(), now);
        let (ptx, _prx) = channel();
        publish(&st, &ptx, addr(1), "b25l".into());
    }
    let (st, _) = durable_state(dir.path(), now + 7200);
    let (ftx, mut frx) = channel();
    st.mailbox.flush_queue(&addr(1), &ftx).await;
    assert!(frx.try_recv().is_err());
}
