// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::io::Write;
use std::path::Path;
use std::process::{ChildStdin, Command};

use crate::process::Process;
use crate::{Paths, World};

/// A peer that runs an earlier release of the client in a process of its own
/// (`released/`). It follows one command at a time.
pub struct ReleasedPeer {
    name: String,
    card: String,
    member_id: String,
    process: Process,
    input: ChildStdin,
}

impl ReleasedPeer {
    pub(crate) fn start(world: &World, home: &Path, name: &str) -> Self {
        let binary = Paths::from_env().released_peer_bin;
        assert!(
            binary.exists(),
            "{} is missing; scripts/e2e.sh builds it",
            binary.display()
        );
        let mut command = Command::new(binary);
        command
            .arg(home)
            .arg(name)
            .arg(world.relay_url())
            .arg(&world.ca.root_pem);
        let (mut process, input) = Process::spawn_with_input("released peer", command);
        let mut line = |prefix: &str| {
            let line = process.wait_for_line(prefix);
            line.trim_start_matches(prefix).to_owned()
        };
        let (card, member_id) = (line("card="), line("member="));
        Self {
            name: name.to_owned(),
            card,
            member_id,
            process,
            input,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn card(&self) -> &str {
        &self.card
    }

    pub fn member_id(&self) -> &str {
        &self.member_id
    }

    /// Takes a contact it met in person.
    pub fn add(&mut self, card: &str) {
        self.follow(&format!("add {card}"));
    }

    pub fn joined(&mut self, group: &str) {
        self.follow(&format!("joined {group}"));
    }

    pub fn send(&mut self, group: &str, text: &str) {
        self.follow(&format!("send {group} {text}"));
    }

    /// Waits for a message in any chat.
    pub fn expect(&mut self, text: &str) {
        self.follow(&format!("expect {text}"));
    }

    fn follow(&mut self, command: &str) {
        writeln!(self.input, "{command}").expect("write to the released peer");
        self.process.wait_for_line("followed");
    }
}
