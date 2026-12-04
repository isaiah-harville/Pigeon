#!/usr/bin/env bash
# The repository check: Rust formatting, lints, tests, and file length.
# With --all (macOS only), also rebuilds the FFI XCFramework, runs the Swift
# FFI tests, and compiles the iOS app for a generic device.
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

step cargo fmt --all --check
step cargo clippy --workspace --all-targets --locked -- -D warnings
step cargo test --workspace --locked
step cargo test --locked -p pigeon-core --test group_sizes -- --ignored \
  a_full_group_stays_within_its_size_budget
step cargo test --release --locked -p pigeon-core --test group_batched_creation -- --ignored \
  creating_a_full_group_adds_every_invitee_and_delivers_every_welcome
step sh scripts/check-file-length.sh

if [[ "$all" == true ]]; then
  step bash pigeon-ffi/build-xcframework.sh
  step swift test --package-path Pigeon/PigeonFFI
  step xcodebuild build -project Pigeon/Pigeon.xcodeproj -scheme Pigeon \
    -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
fi
