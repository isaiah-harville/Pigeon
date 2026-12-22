// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Relay TLS as a user meets it.

use pigeon_e2e::{ProxyGroups, World};

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn classical_only_proxy_is_refused_with_a_post_quantum_hint() {
    let world = World::start_with(ProxyGroups::ClassicalOnly("prime256v1"));
    let mut peer = world.peer("Probe");
    peer.start_hub();
    let status = peer.expect_status("an offline status", |status| status.contains("offline"));
    assert!(status.contains("X25519MLKEM768"), "{status}");
    eprintln!("classical-only proxy: {status}");
}
