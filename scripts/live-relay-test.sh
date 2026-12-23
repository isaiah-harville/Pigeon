#!/usr/bin/env bash
# Runs the app's live relay test (PigeonTests/LiveRelayTests) against a real
# pigeon-relay on this Mac. The app talks to relays only over TLS, so the
# script puts a TLS proxy in front of the relay with a certificate from a
# throwaway CA. The CA, its key, and the relay state are generated into a
# temporary directory and deleted on exit. The CA is trusted only by a
# simulator the script creates for this run and deletes afterwards.
#
# Needs macOS with Xcode, cargo, openssl, and uv. Build the XCFramework first:
#   bash crates/pigeon-ffi/build-xcframework.sh
#
# Usage: scripts/live-relay-test.sh
# Environment:
#   PIGEON_LIVE_DEVICE_TYPE  simulator device type (default iPhone 17 Pro)
#   PIGEON_LIVE_RELAY_PORT   relay port on 127.0.0.1 (default 28080)
#   PIGEON_LIVE_TLS_PORT     TLS proxy port on localhost (default 28443)
#   The second relay, for moves between relays, listens one port above each.
set -euo pipefail

cd "$(dirname "$0")/.."
root=$(pwd)

device_type=${PIGEON_LIVE_DEVICE_TYPE:-com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro}
relay_port=${PIGEON_LIVE_RELAY_PORT:-28080}
tls_port=${PIGEON_LIVE_TLS_PORT:-28443}
second_relay_port=$((relay_port + 1))
second_tls_port=$((tls_port + 1))

if [[ ! -d sdks/swift/PigeonClientSDKBindings.xcframework ]]; then
  echo "error: the XCFramework is missing. Run bash crates/pigeon-ffi/build-xcframework.sh first." >&2
  exit 2
fi

work=$(mktemp -d)
relay_pid=""
proxy_pid=""
second_relay_pid=""
second_proxy_pid=""
simulator=""

cleanup() {
  [[ -n "$second_proxy_pid" ]] && kill "$second_proxy_pid" 2>/dev/null || true
  [[ -n "$second_relay_pid" ]] && kill "$second_relay_pid" 2>/dev/null || true
  [[ -n "$proxy_pid" ]] && kill "$proxy_pid" 2>/dev/null || true
  [[ -n "$relay_pid" ]] && kill "$relay_pid" 2>/dev/null || true
  if [[ -n "$simulator" ]]; then
    xcrun simctl shutdown "$simulator" 2>/dev/null || true
    xcrun simctl delete "$simulator" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

wait_for_line() {
  local file=$1 line=$2
  for _ in $(seq 1 100); do
    grep -q "$line" "$file" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "error: timed out waiting for \"$line\" in $file:" >&2
  cat "$file" >&2
  return 1
}

echo "==> generating a throwaway CA and a localhost certificate in $work"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=Pigeon live relay test CA" \
  -keyout "$work/ca.key" -out "$work/ca.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" \
  -keyout "$work/leaf.key" -out "$work/leaf.csr" 2>/dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n' \
  >"$work/leaf.ext"
openssl x509 -req -in "$work/leaf.csr" -CA "$work/ca.pem" -CAkey "$work/ca.key" \
  -CAcreateserial -days 1 -extfile "$work/leaf.ext" -out "$work/leaf.pem" 2>/dev/null

echo "==> building and starting pigeon-relay on 127.0.0.1:$relay_port and :$second_relay_port"
cargo build --locked --manifest-path crates/pigeon-relay/Cargo.toml
PIGEON_RELAY_ADDR="127.0.0.1:$relay_port" \
  PIGEON_RELAY_STATE_DIR="$work/state" \
  PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS=8 \
  "$root/target/debug/pigeon-relay" >"$work/relay.log" 2>&1 &
relay_pid=$!
wait_for_line "$work/relay.log" "pigeon-relay listening"
PIGEON_RELAY_ADDR="127.0.0.1:$second_relay_port" \
  PIGEON_RELAY_STATE_DIR="$work/second-state" \
  PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS=8 \
  "$root/target/debug/pigeon-relay" >"$work/second-relay.log" 2>&1 &
second_relay_pid=$!
wait_for_line "$work/second-relay.log" "pigeon-relay listening"

echo "==> starting the TLS proxies on localhost:$tls_port and localhost:$second_tls_port"
uv run --no-project python scripts/live-relay/tls_proxy.py \
  "$tls_port" "$relay_port" "$work/leaf.pem" "$work/leaf.key" >"$work/proxy.log" 2>&1 &
proxy_pid=$!
wait_for_line "$work/proxy.log" "tls proxy listening"
uv run --no-project python scripts/live-relay/tls_proxy.py \
  "$second_tls_port" "$second_relay_port" "$work/leaf.pem" "$work/leaf.key" \
  >"$work/second-proxy.log" 2>&1 &
second_proxy_pid=$!
wait_for_line "$work/second-proxy.log" "tls proxy listening"

echo "==> creating a simulator that trusts the throwaway CA"
simulator=$(xcrun simctl create "Pigeon live relay test" "$device_type")
xcrun simctl boot "$simulator"
xcrun simctl keychain "$simulator" add-root-cert "$work/ca.pem"

echo "==> running PigeonTests/LiveRelayTests"
status=0
TEST_RUNNER_PIGEON_LIVE_RELAY_URL="wss://localhost:$tls_port/ws" \
  TEST_RUNNER_PIGEON_LIVE_SECOND_RELAY_URL="wss://localhost:$second_tls_port/ws" \
  TEST_RUNNER_PIGEON_LIVE_SECOND_PROXY_LOG="$work/second-proxy.log" \
  xcodebuild test -project apps/ios/Pigeon.xcodeproj -scheme Pigeon \
  -derivedDataPath target/xcode \
  -destination "id=$simulator" ARCHS=arm64 -parallel-testing-enabled NO \
  -only-testing:PigeonTests/LiveRelayTests || status=$?

if [[ $status -ne 0 ]]; then
  echo "==> relay log" >&2
  cat "$work/relay.log" >&2
fi
exit "$status"
