// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Per-source limits for clients behind a reverse proxy.

use std::net::SocketAddr;

use super::{Socket, config, start};
use crate::app;
use crate::proxy::TrustedProxies;

const SOCKETS_PER_SOURCE: usize = 32;

/// Opens every socket one source may have, as a client the proxy names
/// `first`, then tries one more as `second`. Returns that one's status.
fn status_after_a_full_source(address: SocketAddr, first: &str, second: &str) -> u16 {
    let open =
        |client: &str| Socket::upgrade_with(address, "/ws", &format!("X-Real-IP: {client}\r\n"));
    let sockets: Vec<_> = (0..SOCKETS_PER_SOURCE).map(|_| open(first)).collect();
    assert!(sockets.iter().all(|(_, status)| *status == 101));
    open(second).1
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_behind_a_trusted_range_are_limited_one_by_one() {
    for (proxies, second_client) in [("127.0.0.0/8", 101), ("10.42.0.0/16", 503)] {
        let directory = tempfile::tempdir().unwrap();
        let mut settings = config(&directory);
        settings.trusted_proxies = TrustedProxies::parse(proxies).unwrap();
        let (address, server) = start(app::build_state(settings).unwrap()).await;
        let status = status_after_a_full_source(address, "192.0.2.1", "192.0.2.2");
        assert_eq!(status, second_client, "{proxies}");
        server.abort();
    }
}
