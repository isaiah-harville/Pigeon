#!/usr/bin/env bash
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

if [[ -z "${CI:-}" ]]; then
  needed_gb=15
  [[ "$all" == false ]] || needed_gb=30
  step bash scripts/clean.sh --before-build "$needed_gb"
fi

if ! command -v xfmt >/dev/null 2>&1; then
  echo "error: xfmt is missing. Install it with \`cargo install xfmt --locked\`, or download the version in xfmt.toml from https://github.com/Harville-Labs/xfmt/releases, then rerun." >&2
  exit 1
fi
step xfmt --check .
step cargo test --workspace --locked
step cargo test --locked -p pigeon-ffi --features history
step cargo test --locked -p pigeon-client --features system-trust --lib -- tls:: certificate_tests::
step cargo test --locked -p pigeon-core --test group_sizes -- --ignored \
  a_full_group_stays_within_its_size_budget
step cargo test --release --locked -p pigeon-core --test group_batched_creation -- --ignored
step go -C proto/directory/go test -count=1 ./...
step bash scripts/test-clean.sh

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
  step uv run --directory sdks/python --locked pytest
fi
