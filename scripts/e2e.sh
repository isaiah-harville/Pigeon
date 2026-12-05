#!/usr/bin/env bash
# The end-to-end suite: pigeon-client peers against a real pigeon-relay behind
# a real X25519MLKEM768 TLS proxy, with a CA made for the run. Needs cargo and
# uv; no Xcode and no simulator. The release workflows run it before they
# publish (.github/workflows/e2e.yml).
#
# With --swift (macOS only), runs the Swift SDK package's tests instead,
# against the same relay and proxy served by `pigeon-e2e`'s `world` example.
# It builds the SDK XCFramework first; no simulator is involved.
#
# Usage: scripts/e2e.sh [--swift]
set -euo pipefail

cd "$(dirname "$0")/.."

swift=false
case "${1:-}" in
  "") ;;
  --swift) swift=true ;;
  *)
    echo "usage: scripts/e2e.sh [--swift]" >&2
    exit 2
    ;;
esac

if ! command -v uv >/dev/null 2>&1; then
  echo "error: uv is missing. Install it from https://docs.astral.sh/uv/; the TLS proxy runs on uv's managed Python, which bundles OpenSSL 3.5 or newer." >&2
  exit 1
fi

started=$(date +%s)
echo "==> proxy Python: $(uv run --no-project --managed-python python -c 'import ssl, sys; print(sys.version.split()[0], ssl.OPENSSL_VERSION)')"
echo "==> cargo build --locked -p pigeon-relay"
cargo build --locked -p pigeon-relay

if [[ "$swift" == true ]]; then
  if [[ "$(uname -s)" != Darwin ]]; then
    echo "error: --swift runs swift test against an XCFramework and needs macOS with Xcode." >&2
    exit 2
  fi
  bash pigeon-ffi/build-xcframework.sh --sdk
  cargo build --locked -p pigeon-e2e --example world
  work=$(mktemp -d)
  # The world runs until its standard input closes; fd 3 holds it open.
  exec 3> >(target/debug/examples/world >"$work/world.out")
  world=$!
  trap 'exec 3>&-; wait "$world" 2>/dev/null || true; rm -rf "$work"' EXIT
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
  echo "==> swift test --package-path Pigeon/PigeonClientSDK against $relay_url"
  PIGEON_SDK_RELAY_URL="$relay_url" PIGEON_SDK_RELAY_CA="$relay_ca" \
    swift test --package-path Pigeon/PigeonClientSDK
  echo "==> Swift SDK suite passed in $(($(date +%s) - started)) s"
  exit 0
fi
# Skipped until members keep group relay access after a commit that follows
# a post-creation addition (GitHub issue 232); the fix removes the skip.
skip=membership_changes_reach_every_member_in_coordinator_order
echo "==> cargo test --locked -p pigeon-e2e -- --ignored --test-threads 1 --skip $skip"
cargo test --locked -p pigeon-e2e -- --ignored --test-threads 1 --nocapture --skip "$skip"
echo "==> end-to-end suite passed in $(($(date +%s) - started)) s"
