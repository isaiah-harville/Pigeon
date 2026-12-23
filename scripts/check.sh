#!/usr/bin/env bash
# The repository check: Rust formatting, lints, tests, the Go sample, file
# length, Swift formatting, and the classical-crypto bans (Swift CryptoKit and cargo-deny).
# With --all (macOS only), also rebuilds the XCFramework the app and the
# messaging SDK share, runs both packages' Swift tests, compiles the iOS app for a
# generic device and its tests for the simulator, and builds, lints, and tests
# the Python package.
#
# Usage: scripts/check.sh [--all]
set -euo pipefail

cd "$(dirname "$0")/.."

all=false
case "${1:-}" in
  "") ;;
  --all) all=true ;;
  *)
    echo "usage: scripts/check.sh [--all]" >&2
    exit 2
    ;;
esac

if [[ "$all" == true && "$(uname -s)" != Darwin ]]; then
  echo "error: --all builds the iOS app and needs macOS with Xcode. Run scripts/check.sh without it here." >&2
  exit 2
fi

step() {
  echo "==> $*"
  "$@"
}

# CI starts from a clean machine that GitHub sizes and deletes.
if [[ -z "${CI:-}" ]]; then
  needed_gb=15
  [[ "$all" == false ]] || needed_gb=30
  step bash scripts/clean.sh --before-build "$needed_gb"
fi

step cargo fmt --all --check
step cargo clippy --workspace --all-targets --locked -- -D warnings
step cargo test --workspace --locked
step cargo clippy --locked -p pigeon-ffi --all-targets -- -D warnings
step cargo clippy --locked -p pigeon-ffi --features sdk --all-targets -- -D warnings
step cargo clippy --locked -p pigeon-ffi --features history --all-targets -- -D warnings
step cargo test --locked -p pigeon-ffi --features history
step cargo clippy --locked -p pigeon-client -p pigeon-ffi --features system-trust --all-targets -- -D warnings
step cargo test --locked -p pigeon-client --features system-trust --lib -- tls:: certificate_tests::
step cargo test --locked -p pigeon-core --test group_sizes -- --ignored \
  a_full_group_stays_within_its_size_budget
step cargo test --release --locked -p pigeon-core --test group_batched_creation -- --ignored
step bash scripts/test-clean.sh
step sh scripts/check-directory-go.sh
step sh scripts/check-file-length.sh
step sh scripts/check-swift-classical-crypto.sh
step sh scripts/check-swift-icloud.sh
step sh scripts/check-swift-format.sh

if ! cargo deny --version >/dev/null 2>&1; then
  echo "error: cargo-deny is missing. Install it with \`cargo install --locked cargo-deny\`, then rerun." >&2
  exit 1
fi
step cargo deny check advisories bans licenses sources

if [[ "$all" == true ]]; then
  step bash crates/pigeon-ffi/build-xcframework.sh
  step swift test --package-path apps/ios/PigeonFFI
  step swift test --package-path sdks/swift
  step xcodebuild build -project apps/ios/Pigeon.xcodeproj -scheme Pigeon \
    -derivedDataPath target/xcode \
    -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
  step xcodebuild build-for-testing -project apps/ios/Pigeon.xcodeproj -scheme Pigeon \
    -derivedDataPath target/xcode \
    -destination 'generic/platform=iOS Simulator' ARCHS=arm64 CODE_SIGNING_ALLOWED=NO
  if ! command -v uv >/dev/null 2>&1; then
    echo "error: uv is missing. Install it from https://docs.astral.sh/uv/, then rerun." >&2
    exit 1
  fi
  step uv run --directory sdks/python --locked ruff format --check
  step uv run --directory sdks/python --locked ruff check
  step uv run --directory sdks/python --locked ty check
  step uv run --directory sdks/python --locked pytest
fi
