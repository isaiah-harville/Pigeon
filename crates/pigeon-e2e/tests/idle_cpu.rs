// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How much CPU online peers spend when nothing happens: a formed group of
//! fifteen sits idle for a minute with every hub connected. Phones pay for
//! this in battery, so it is measured rather than asserted tightly.

use std::time::Duration;

use pigeon_e2e::group;
use pigeon_e2e::{own_cpu_time, World};

const JOINERS: usize = 14;
const IDLE: Duration = Duration::from_secs(60);

/// Idle peers may use at most this share of one core between them. The
/// measured figure is printed; this bound only catches a busy loop.
const MAX_IDLE_CORES: f64 = 0.05;

#[test]
#[ignore = "needs a built pigeon-relay and uv; takes over a minute; run scripts/measure-client-cpu.sh"]
fn idle_peers_in_a_formed_group_use_almost_no_cpu() {
    let world = World::start();
    let mailboxes = world.another_relay("members");
    let (mut owner, mut members) = group::flock(&world, &mailboxes, JOINERS);
    let mut joiners: Vec<_> = members.iter_mut().collect();
    group::create(&mut owner, &mut joiners, &world.relay_url());
    // Let the last receipts and acknowledgements settle before measuring.
    std::thread::sleep(Duration::from_secs(5));

    eprintln!("the group formed; measuring {IDLE:?} of idle");
    let before = own_cpu_time();
    std::thread::sleep(IDLE);
    let cpu = own_cpu_time() - before;

    let cores = cpu.as_secs_f64() / IDLE.as_secs_f64();
    eprintln!(
        "{} idle peers spent {cpu:?} of CPU in {IDLE:?}: {cores:.4} cores",
        JOINERS + 1
    );
    assert!(
        cores <= MAX_IDLE_CORES,
        "{} idle peers used {cores:.4} cores, over {MAX_IDLE_CORES}",
        JOINERS + 1
    );
}
