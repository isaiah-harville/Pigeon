// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Serves the harness's relay, behind its X25519MLKEM768 TLS proxy and a CA
//! made for the run, to clients outside Rust such as the Swift SDK's tests.
//! Prints `relay_url=<url>` and `relay_ca=<pem path>`, then runs until its
//! standard input closes, and stops the relay and the proxy on the way out.
//! `scripts/e2e.sh --swift` drives it.

use std::io::{Read, Write};

use pigeon_e2e::World;

fn main() {
    let world = World::start();
    println!("relay_url={}", world.relay_url());
    println!("relay_ca={}", world.ca.root_pem.display());
    std::io::stdout()
        .flush()
        .expect("print the relay's address");
    let mut rest = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut rest);
}
