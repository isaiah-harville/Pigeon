#!/usr/bin/env bash
# Time one client takes to send and to receive a 1:1 message with 50, 100, and
# 200 device chats open, in a release build. Fails if a send with 200 chats
# takes 50 ms or more. Each write is flushed to the drive, so a busy or slow
# disk shows in the result.
set -euo pipefail

cd "$(dirname "$0")/.."

cargo test --locked --release -p pigeon-client --lib -- \
  --ignored --exact --nocapture \
  client::tests::send_cost::a_send_with_200_device_chats_takes_under_50_ms
