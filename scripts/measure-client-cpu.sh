#!/usr/bin/env bash
# CPU that pigeon-client peers spend in two release-build scenarios against a
# real relay: fifteen peers idle for a minute in a formed group
# (crates/pigeon-e2e/tests/idle_cpu.rs), and a fourteen-member group forming over
# the relay (crates/pigeon-e2e/tests/welcome_drops.rs). Each run prints the CPU the
# test process used; the relay and TLS proxy are separate processes and are
# not counted. Needs cargo and uv, like scripts/e2e.sh.
#
# Usage: scripts/measure-client-cpu.sh [runs]   (default 3)
set -euo pipefail

cd "$(dirname "$0")/.."

runs=${1:-3}
cargo build --locked -p pigeon-relay
cargo test --locked --release -p pigeon-e2e --test idle_cpu --test welcome_drops --no-run

for run in $(seq 1 "$runs"); do
  echo "==> run $run of $runs"
  cargo test --locked --release -p pigeon-e2e --test idle_cpu -- \
    --ignored --nocapture idle_peers 2>&1 | grep -E "idle peers spent|test result"
  cargo test --locked --release -p pigeon-e2e --test welcome_drops -- \
    --ignored --nocapture a_group_whose_welcome_exceeds 2>&1 | grep -E "formed over the relay|test result"
done
