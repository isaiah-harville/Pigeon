// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pigeon_client::relay::{drain_to_spool, DrainReport};
use pigeon_client::spool::Spool;
use pigeon_client::tls::ClientConfig;
use pigeon_client::wake::WakeSettings;
use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256};

use crate::Peer;

/// What stands in for APNs: a loopback listener the relay's push gateway
/// connects to, with a P-256 provider key made for the run. Each connection
/// it accepts is one push; it closes them unanswered, so nothing leaves the
/// machine.
pub struct FakeApns {
    listener: TcpListener,
    key_pem: String,
}

impl FakeApns {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the push listener");
        listener
            .set_nonblocking(true)
            .expect("make the push listener nonblocking");
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .expect("make the run's APNs provider key");
        Self {
            listener,
            key_pem: key.serialize_pem(),
        }
    }

    /// A push gateway that sends here, at most once a second per mailbox.
    pub fn relay_env(&self) -> Vec<(&'static str, String)> {
        let port = self
            .listener
            .local_addr()
            .expect("push listener port")
            .port();
        vec![
            ("PIGEON_APNS_TEAM_ID", "E2ETEAM".into()),
            ("PIGEON_APNS_KEY_ID", "E2EKEY".into()),
            ("PIGEON_APNS_TOPIC", "app.pigeon.e2e".into()),
            ("PIGEON_APNS_KEY_PEM", self.key_pem.clone()),
            ("PIGEON_APNS_HOST", format!("127.0.0.1:{port}")),
            ("PIGEON_APNS_MIN_INTERVAL_SECS", "1".into()),
        ]
    }

    /// Forgets every push so far.
    pub fn clear(&self) {
        while self.listener.accept().is_ok() {}
    }

    /// Waits up to `within` for a push and returns whether one came.
    pub fn wait_for_push(&self, within: Duration) -> bool {
        let started = Instant::now();
        while started.elapsed() < within {
            if self.listener.accept().is_ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

/// What a notification service extension does on a push: drains `peer`'s
/// relays into `spool` with its root seed alone, without its vault.
pub fn drain_as_extension(peer: &Peer, spool: &Spool, tls: Arc<ClientConfig>) -> DrainReport {
    let (seed, settings) = {
        let client = peer.client();
        (
            client.root_seed().expect("the root seed"),
            WakeSettings::of(&client, None, None),
        )
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start the extension's runtime");
    runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        drain_to_spool(&seed, &settings, spool, tls, deadline).await
    })
}
