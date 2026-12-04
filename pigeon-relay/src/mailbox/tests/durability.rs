// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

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
    assert_eq!(
        (id.as_str(), ciphertext.as_str()),
        (stored_id.as_str(), "b25l")
    );

    st.mailbox.ack(&addr(1), &stored_id);
    drop(st);
    let (st, _) = durable_state(dir.path(), now);
    let (ftx, mut frx) = channel();
    st.mailbox.flush_queue(&addr(1), &ftx).await;
    assert!(
        frx.try_recv().is_err(),
        "an acked envelope came back after restart"
    );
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
