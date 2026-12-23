// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::PathBuf;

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
