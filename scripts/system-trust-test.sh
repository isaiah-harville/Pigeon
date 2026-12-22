#!/usr/bin/env bash
# Shows that an SDK client on iOS uses a relay whose root certificate the user
# installed on the device. It serves a real relay behind TLS with a throwaway
# CA (pigeon-e2e's `world` example) and runs
# crates/pigeon-ffi/tests/sdk_system_trust.rs in a simulator made for the run,
# before and after installing the CA there. The simulator is deleted on exit.
# Nothing on this Mac trusts the CA.
#
# Needs macOS with Xcode, cargo, and uv.
#
# Usage: scripts/system-trust-test.sh
# Environment:
#   PIGEON_LIVE_DEVICE_TYPE  simulator device type (default iPhone 17 Pro)
set -euo pipefail

cd "$(dirname "$0")/.."

device_type=${PIGEON_LIVE_DEVICE_TYPE:-com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro}
work=$(mktemp -d)
simulator=""
world=""

cleanup() {
  if [[ -n "$world" ]]; then
    exec 3>&-
    wait "$world" 2>/dev/null || true
  fi
  if [[ -n "$simulator" ]]; then
    xcrun simctl shutdown "$simulator" 2>/dev/null || true
    xcrun simctl delete "$simulator" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

echo "==> building the relay, its harness, and the test for the simulator"
cargo build --locked -p pigeon-relay
cargo build --locked -p pigeon-e2e --example world
IPHONEOS_DEPLOYMENT_TARGET=26.0 cargo test --locked -p pigeon-ffi --features system-trust \
  --target aarch64-apple-ios-sim --test sdk_system_trust --no-run --message-format json \
  >"$work/build.json"
test_binary=$(sed -n 's/.*"name":"sdk_system_trust".*"executable":"\([^"]*\)".*/\1/p' "$work/build.json")

# The world runs until its standard input closes; fd 3 holds it open.
exec 3> >(target/debug/examples/world >"$work/world.out")
world=$!
for _ in $(seq 1 300); do
  grep -q '^relay_ca=' "$work/world.out" 2>/dev/null && break
  sleep 0.1
done
relay_url=$(sed -n 's/^relay_url=//p' "$work/world.out")
relay_ca=$(sed -n 's/^relay_ca=//p' "$work/world.out")
if [[ -z "$relay_url" || -z "$relay_ca" ]]; then
  echo "error: the harness relay did not start; its output:" >&2
  cat "$work/world.out" >&2
  exit 1
fi

echo "==> creating a simulator"
simulator=$(xcrun simctl create "Pigeon system trust test" "$device_type")
xcrun simctl bootstatus "$simulator" -b >/dev/null

run() {
  echo "==> $1"
  SIMCTL_CHILD_PIGEON_SDK_RELAY_URL="$relay_url" \
    xcrun simctl spawn "$simulator" "$test_binary" --ignored --exact "$1"
}

run a_relay_is_refused_while_its_root_is_not_installed
echo "==> installing the relay's root in the simulator"
xcrun simctl keychain "$simulator" add-root-cert "$relay_ca"
run a_relay_is_used_once_its_root_is_installed
run an_installed_root_does_not_vouch_for_another_host
