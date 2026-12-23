#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

sdk=""
case "${1:-}" in
"") ;;
--swift | --python) sdk="${1#--}" ;;
*)
  echo "usage: scripts/e2e.sh [--swift | --python]" >&2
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

start_world() {
  cargo build --locked -p pigeon-e2e --example world
  work=$(mktemp -d)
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
}

if [[ "$sdk" == swift ]]; then
  if [[ "$(uname -s)" != Darwin ]]; then
    echo "error: --swift runs swift test against an XCFramework and needs macOS with Xcode." >&2
    exit 2
  fi
  bash crates/pigeon-ffi/build-xcframework.sh
  start_world
  echo "==> swift test --package-path sdks/swift against $relay_url"
  PIGEON_SDK_RELAY_URL="$relay_url" PIGEON_SDK_RELAY_CA="$relay_ca" \
    swift test --package-path sdks/swift
  echo "==> Swift SDK suite passed in $(($(date +%s) - started)) s"
  exit 0
fi

if [[ "$sdk" == python ]]; then
  wheel="${PIGEON_PYTHON_WHEEL:-}"
  if [[ -z "$wheel" ]]; then
    rm -rf target/python-wheels
    echo "==> uv build --wheel sdks/python"
    uv build --wheel --out-dir target/python-wheels sdks/python
    wheel=$(echo target/python-wheels/*.whl)
  fi
  wheel=$(cd "$(dirname "$wheel")" && pwd)/$(basename "$wheel")
  start_world
  export UV_PROJECT_ENVIRONMENT="$work/venv"
  uv sync --directory sdks/python --locked --no-install-project
  echo "==> pytest sdks/python with $(basename "$wheel") against $relay_url"
  PIGEON_SDK_RELAY_URL="$relay_url" PIGEON_SDK_RELAY_CA="$relay_ca" \
    uv run --directory sdks/python --no-sync --with "$wheel" pytest -v -rs
  echo "==> Python SDK suite passed in $(($(date +%s) - started)) s"
  exit 0
fi
echo "==> cargo build --locked, the released client"
cargo build --locked --manifest-path crates/pigeon-e2e/released/Cargo.toml --target-dir target/released-peer
echo "==> cargo test --locked -p pigeon-e2e -- --ignored --test-threads 1"
cargo test --locked -p pigeon-e2e -- --ignored --test-threads 1 --nocapture
echo "==> end-to-end suite passed in $(($(date +%s) - started)) s"
