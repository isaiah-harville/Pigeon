// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::json;
use tokio::sync::Semaphore;

use super::group::{keys, register};
use super::{config, start, Socket};
use crate::app;
use crate::limits::{MAX_GROUP_FRAME_BYTES, MAX_GROUP_ITEM_BYTES, MAX_GROUP_PRE_AUTH_FRAME_BYTES};

async fn wait_for_available(budget: &Semaphore, expected: impl Fn(usize) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !expected(budget.available_permits()) {
        assert!(
            Instant::now() < deadline,
            "inbound budget stuck at {} available bytes",
            budget.available_permits()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn authenticated_group_sockets_share_one_inbound_byte_budget() {
    let directory = tempfile::tempdir().unwrap();
    let mut settings = config(&directory);
    settings.max_inbound_bytes = MAX_GROUP_FRAME_BYTES;
    settings.group.max_total_bytes = 2 * MAX_GROUP_ITEM_BYTES;
    settings.group.max_fetch_batch_bytes = MAX_GROUP_ITEM_BYTES;
    let state = app::build_state(settings).unwrap();
    let budget = Arc::clone(&state.sockets.inbound_bytes);
    let keys = keys();
    register(&state, &keys);
    let (address, server) = start(state).await;

    let mut writer = Socket::connect(address);
    writer.authenticate(0, &keys[0]);
    let ciphertext = B64.encode(vec![0xa5_u8; MAX_GROUP_ITEM_BYTES]);
    writer.send(json!({"type":"append","ciphertext":ciphertext}));
    assert_eq!(writer.receive()["type"], "appended");
    wait_for_available(&budget, |available| available == MAX_GROUP_FRAME_BYTES).await;

    let mut holder = Socket::connect(address);
    holder.authenticate(1, &keys[1]);
    let held = MAX_GROUP_FRAME_BYTES - MAX_GROUP_PRE_AUTH_FRAME_BYTES - 64 * 1024;
    holder
        .try_send_partial(MAX_GROUP_FRAME_BYTES - 1024, &vec![b' '; held])
        .unwrap();
    let most = MAX_GROUP_FRAME_BYTES - held + MAX_GROUP_PRE_AUTH_FRAME_BYTES;
    wait_for_available(&budget, |available| available <= most).await;

    let mut blocked = Socket::connect(address);
    blocked.authenticate(2, &keys[2]);
    blocked
        .0
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let _ = blocked.try_send_partial(
        MAX_GROUP_FRAME_BYTES - 1024,
        &vec![b' '; MAX_GROUP_FRAME_BYTES - 2048],
    );
    blocked.expect_closed();
    assert!(budget.available_permits() <= most);

    drop(holder);
    wait_for_available(&budget, |available| available == MAX_GROUP_FRAME_BYTES).await;
    let mut reader = Socket::connect(address);
    reader.authenticate(1, &keys[1]);
    reader.send(json!({"type":"fetch","after_cursor":0}));
    assert_eq!(reader.receive()["entries"][0]["ciphertext"], ciphertext);
    writer.send(json!({"type":"append","ciphertext":ciphertext}));
    assert_eq!(writer.receive()["type"], "appended");
    server.abort();
}
