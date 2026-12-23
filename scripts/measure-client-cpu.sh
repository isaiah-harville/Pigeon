#!/usr/bin/env bash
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
