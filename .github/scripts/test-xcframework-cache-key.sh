#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p "$fixture/.github/scripts"
cp "$repo_root/.github/scripts/xcframework-cache-key.sh" "$fixture/.github/scripts/"
git -C "$fixture" init -q

write() {
  mkdir -p "$(dirname "$fixture/$1")"
  printf '%s\n' "$2" > "$fixture/$1"
  git -C "$fixture" add "$1"
}

key() {
  bash "$fixture/.github/scripts/xcframework-cache-key.sh"
}

inputs=(
  Cargo.toml
  Cargo.lock
  rust-toolchain.toml
  crates/pigeon-client/src/route/mod.rs
  crates/pigeon-core/proto/pigeon/wire/v1/client.proto
  crates/pigeon-ffi/build-xcframework.sh
  crates/pigeon-mesh/src/lib.rs
)
for path in "${inputs[@]}" apps/ios/Pigeon/PigeonApp.swift; do
  write "$path" baseline
done

for path in "${inputs[@]}"; do
  before="$(key)"
  write "$path" changed
  [[ "$(key)" != "$before" ]] || {
    echo "error: a change to $path kept the XCFramework cache key" >&2
    exit 1
  }
done

before="$(key)"
write apps/ios/Pigeon/PigeonApp.swift changed
[[ "$(key)" == "$before" ]] || {
  echo "error: an app-only change replaced the XCFramework cache key" >&2
  exit 1
}
