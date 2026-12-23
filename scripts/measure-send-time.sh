#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

cargo test --locked --release -p pigeon-client --lib -- \
  --ignored --exact --nocapture \
  client::tests::send_cost::a_send_with_200_device_chats_takes_under_50_ms
