// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A group registered at the relay's default proof of work. The harness asks
//! for little work everywhere else.

use std::time::Duration;

use pigeon_e2e::scenario::pair;
use pigeon_e2e::{group, World};

/// About 262,000 hashes on average, and by chance many times that. A debug
/// build on a busy machine does some 20,000 a second, so this allows for
/// about twenty times the average.
const ADMISSION_WITHIN: Duration = Duration::from_secs(300);

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_forms_at_the_relays_default_admission_work() {
    let world = World::start_with_default_admission();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);

    group::start(&alice, &[&mut bob], &world.relay_url());

    let took = bob.wait_until_within(ADMISSION_WITHIN, "joining the group", |client| {
        client.groups().is_ok_and(|groups| groups.len() == 1)
    });
    eprintln!("group formed at the default admission work in {took:?}");
}
