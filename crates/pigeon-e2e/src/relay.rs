// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::process::{free_port, Process};
use crate::Paths;

/// The proof of work the relay asks for before it registers a new group. At the
/// relay's default a debug build can spend a minute on it, by chance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Quick,
    RelayDefault,
}

const ADMISSION_VARIABLE: &str = "PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS";
/// As in `scripts/live-relay-test.sh`.
const QUICK_ADMISSION_BITS: &str = "8";

/// A `pigeon-relay` process on a loopback port with its own state directory.
pub struct Relay {
    bin: PathBuf,
    state_dir: PathBuf,
    port: u16,
    coordinator_seed: String,
    env: Vec<(&'static str, String)>,
    admission: Admission,
    process: Process,
}

impl Relay {
    pub fn start(paths: &Paths, state_dir: PathBuf) -> Self {
        Self::start_with_env(paths, state_dir, Vec::new(), Admission::Quick)
    }

    /// Starts a relay with extra environment variables, such as a push
    /// gateway's.
    pub fn start_with_env(
        paths: &Paths,
        state_dir: PathBuf,
        env: Vec<(&'static str, String)>,
        admission: Admission,
    ) -> Self {
        if !paths.relay_bin.is_file() {
            panic!(
                "no relay binary at {}. Run scripts/e2e.sh, which builds it, or set PIGEON_E2E_RELAY_BIN",
                paths.relay_bin.display()
            );
        }
        let port = free_port();
        let coordinator_seed = random_hex::<32>();
        let process = spawn(
            &paths.relay_bin,
            &state_dir,
            port,
            &coordinator_seed,
            &env,
            admission,
        );
        Self {
            bin: paths.relay_bin.clone(),
            state_dir,
            port,
            coordinator_seed,
            env,
            admission,
            process,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The size in bytes of each Welcome drop the relay holds.
    pub fn welcome_drops(&self) -> Vec<usize> {
        let path = self.state_dir.join("welcome_drops.sqlite3");
        let store = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap_or_else(|error| panic!("open {}: {error}", path.display()));
        let mut query = store
            .prepare("SELECT LENGTH(welcome) FROM drops")
            .expect("query the Welcome drops");
        query
            .query_map([], |row| row.get::<_, i64>(0))
            .expect("read the Welcome drops")
            .map(|size| size.expect("a drop size") as usize)
            .collect()
    }

    /// How many envelopes wait in the relay's invite and reply inboxes.
    pub fn invite_envelopes(&self) -> usize {
        let path = self.state_dir.join("invites.sqlite3");
        let store = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap_or_else(|error| panic!("open {}: {error}", path.display()));
        store
            .query_row("SELECT COUNT(*) FROM envelopes", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("count the invite envelopes") as usize
    }

    /// Kills the relay and starts it again on the same port, state
    /// directory, and coordinator key, as an operator's restart would.
    pub fn restart(&mut self) {
        self.kill();
        self.resume();
    }

    /// Kills the relay without any shutdown step. Its proxy keeps accepting
    /// connections and fails each one, as a proxy in front of a crashed
    /// relay does.
    pub fn kill(&mut self) {
        self.process.stop();
    }

    /// Starts a killed relay again on the same port, state directory, and
    /// coordinator key.
    pub fn resume(&mut self) {
        self.process = spawn(
            &self.bin,
            &self.state_dir,
            self.port,
            &self.coordinator_seed,
            &self.env,
            self.admission,
        );
    }
}

fn spawn(
    bin: &Path,
    state_dir: &Path,
    port: u16,
    coordinator_seed: &str,
    env: &[(&'static str, String)],
    admission: Admission,
) -> Process {
    let mut command = Command::new(bin);
    command
        .env("PIGEON_RELAY_ADDR", format!("127.0.0.1:{port}"))
        .env("PIGEON_RELAY_STATE_DIR", state_dir)
        .env("PIGEON_COORDINATOR_MLDSA65_SEED_HEX", coordinator_seed)
        .env_remove(ADMISSION_VARIABLE)
        .envs(env.iter().map(|(name, value)| (name, value)));
    if admission == Admission::Quick {
        command.env(ADMISSION_VARIABLE, QUICK_ADMISSION_BITS);
    }
    let mut process = Process::spawn("pigeon-relay", command);
    process.wait_for_line("pigeon-relay listening");
    process
}

fn random_hex<const N: usize>() -> String {
    let mut bytes = [0u8; N];
    getrandom::getrandom(&mut bytes).expect("OS entropy source");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
