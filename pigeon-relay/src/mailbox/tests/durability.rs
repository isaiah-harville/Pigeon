// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[tokio::test]
async fn published_envelopes_survive_a_restart_until_acked() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    let stored_id = {
        let (st, _) = durable_state(dir.path(), now);
        let ServerMsg::Published { id, .. } = publish(&st, addr(1), "b25l".into()) else {
            panic!("expected a publish receipt")
        };
        id
    };

    let (st, first_id) = durable_state(dir.path(), now);
    assert!(first_id > u64::from_str_radix(&stored_id, 16).unwrap());
    let mut reader = read_mailbox(&st, &addr(1), 1);
    let envelope = reader.next().await.unwrap();
    assert_eq!(envelope["id"], stored_id.as_str());
    assert_eq!(envelope["ciphertext"], "b25l");

    st.mailbox.ack(&addr(1), &stored_id);
    drop(st);
    let (st, _) = durable_state(dir.path(), now);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    assert!(
        received(&mut reader).await.is_empty(),
        "an acked envelope came back after restart"
    );
}

#[tokio::test]
async fn expired_envelopes_are_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    let now = crate::clock::now();
    {
        let (st, _) = durable_state(dir.path(), now);
        publish(&st, addr(1), "b25l".into());
    }
    let (st, _) = durable_state(dir.path(), now + 7200);
    let mut reader = read_mailbox(&st, &addr(1), 1);
    assert!(received(&mut reader).await.is_empty());
}
