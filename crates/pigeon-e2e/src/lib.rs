// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! End-to-end fixtures: a real `pigeon-relay`, a real `X25519MLKEM768` TLS
//! proxy in front of it with a CA made for the run, and `pigeon-client` peers
//! that each own a vault in a temporary directory.
//!
//! The scenarios under `tests/` are `#[ignore]`d because they need a built
//! relay and uv. `scripts/e2e.sh` builds the relay and runs them.

pub mod attachment;
mod ca;
pub mod group;
mod peer;
pub mod people;
pub mod person;
mod probe;
mod process;
mod proxy;
mod relay;
mod released;
pub mod scenario;
mod wake;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use pigeon_client::tls::{self, ClientConfig};
use tempfile::TempDir;

pub use ca::ThrowawayCa;
pub use peer::Peer;
pub use probe::{envelope_within, take_envelope_without_ack};
pub use process::own_cpu_time;
pub use proxy::{require_post_quantum_openssl, ProxyGroups, TlsProxy};
pub use relay::{Admission, Relay};
pub use released::ReleasedPeer;
pub use wake::{drain_as_extension, FakeApns};

/// How long any one condition may take before a scenario fails.
pub const DEADLINE: Duration = Duration::from_secs(30);

/// Paths the harness needs, read once from the environment.
#[derive(Clone, Debug)]
pub struct Paths {
    pub repo: PathBuf,
    pub relay_bin: PathBuf,
    pub released_peer_bin: PathBuf,
}

impl Paths {
    /// `PIGEON_E2E_RELAY_BIN` overrides the relay binary, which otherwise is
    /// `target/debug/pigeon-relay` in this workspace.
    pub fn from_env() -> Self {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("pigeon-e2e lives in crates/ inside the repository")
            .to_path_buf();
        let relay_bin = std::env::var_os("PIGEON_E2E_RELAY_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.join("target/debug/pigeon-relay"));
        let released_peer_bin = repo.join("target/released-peer/debug/released-peer");
        Self {
            repo,
            relay_bin,
            released_peer_bin,
        }
    }
}

/// One relay behind one TLS proxy, and the client TLS configuration that
/// trusts the run's CA. Every process stops when this is dropped.
pub struct World {
    pub relay: Relay,
    pub proxy: TlsProxy,
    pub tls: Arc<ClientConfig>,
    pub ca: ThrowawayCa,
    dir: TempDir,
}

impl World {
    /// Starts a relay behind a proxy with OpenSSL's default groups, which
    /// include `X25519MLKEM768`, the only group the client offers.
    pub fn start() -> Self {
        Self::start_with(ProxyGroups::OpenSslDefault)
    }

    pub fn start_with(groups: ProxyGroups) -> Self {
        Self::start_relay(groups, Vec::new(), Admission::Quick)
    }

    /// Starts a relay whose push gateway sends to `apns`.
    pub fn start_with_push(apns: &FakeApns) -> Self {
        Self::start_relay(
            ProxyGroups::OpenSslDefault,
            apns.relay_env(),
            Admission::Quick,
        )
    }

    /// Starts a relay that deletes each ordered group change after `secs`.
    pub fn start_with_changes_kept_for(secs: u64) -> Self {
        Self::start_relay(
            ProxyGroups::OpenSslDefault,
            vec![("PIGEON_COORDINATOR_TTL_SECS", secs.to_string())],
            Admission::Quick,
        )
    }

    /// Starts a relay that asks for as much work before it registers a group
    /// as one an operator runs.
    pub fn start_with_default_admission() -> Self {
        Self::start_relay(
            ProxyGroups::OpenSslDefault,
            Vec::new(),
            Admission::RelayDefault,
        )
    }

    fn start_relay(
        groups: ProxyGroups,
        env: Vec<(&'static str, String)>,
        admission: Admission,
    ) -> Self {
        let paths = Paths::from_env();
        let dir = tempfile::tempdir().expect("create the run's temporary directory");
        let ca = ThrowawayCa::create(dir.path()).expect("make the throwaway CA");
        let relay = Relay::start_with_env(&paths, dir.path().join("relay-state"), env, admission);
        let proxy = TlsProxy::start(&paths, relay.port(), &ca, groups);
        let tls = tls::client_config(&ca.roots())
            .expect("client TLS configuration with the throwaway CA");
        Self {
            relay,
            proxy,
            tls,
            ca,
            dir,
        }
    }

    /// The relay URL a client uses: the proxy, by host name, as in production.
    pub fn relay_url(&self) -> String {
        format!("wss://localhost:{}/ws", self.proxy.port())
    }

    /// A new peer with a fresh identity whose card advertises this relay.
    pub fn peer(&self, name: &str) -> Peer {
        self.peer_on(name, &[self.relay_url()])
    }

    /// A new peer whose card advertises `relays`, in that order.
    pub fn peer_on(&self, name: &str, relays: &[String]) -> Peer {
        Peer::create(
            self.dir.path().join(name),
            name,
            relays.to_vec(),
            self.tls.clone(),
        )
    }

    /// A new online peer on an earlier release of the client.
    pub fn released_peer(&self, name: &str) -> ReleasedPeer {
        ReleasedPeer::start(self, &self.dir.path().join(name), name)
    }

    /// The world's relay behind a second proxy, as after its operator gave it
    /// a new host name.
    pub fn another_address(&self) -> Address {
        Address(TlsProxy::start(
            &Paths::from_env(),
            self.relay.port(),
            &self.ca,
            ProxyGroups::OpenSslDefault,
        ))
    }

    /// Another relay behind its own proxy, trusted through the run's CA, as
    /// an independent operator's relay would be. `name` keeps its state apart.
    pub fn another_relay(&self, name: &str) -> Site {
        let paths = Paths::from_env();
        let relay = Relay::start(&paths, self.dir.path().join(name));
        let proxy = TlsProxy::start(&paths, relay.port(), &self.ca, ProxyGroups::OpenSslDefault);
        Site { relay, proxy }
    }
}

/// Another address of the world's relay.
pub struct Address(TlsProxy);

impl Address {
    pub fn url(&self) -> String {
        format!("wss://localhost:{}/ws", self.0.port())
    }
}

/// A relay beyond the world's first, behind its own proxy.
pub struct Site {
    pub relay: Relay,
    pub proxy: TlsProxy,
}

impl Site {
    pub fn url(&self) -> String {
        format!("wss://localhost:{}/ws", self.proxy.port())
    }
}
