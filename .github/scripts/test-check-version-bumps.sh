#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p \
  "$fixture/.github/scripts" \
  "$fixture/Pigeon/Pigeon/Core/Session" \
  "$fixture/site" \
  "$fixture/pigeon-core/src" \
  "$fixture/pigeon-mesh/src" \
  "$fixture/pigeon-relay/src" \
  "$fixture/pigeon-client" \
  "$fixture/pigeon-cli" \
  "$fixture/Pigeon/PigeonClientSDK" \
  "$fixture/sdks/python"
cp "$repo_root/.github/scripts/check-version-bumps.sh" "$fixture/.github/scripts/"

printf '1.2.0\n' > "$fixture/Pigeon/VERSION"
printf '0.1.0\n' > "$fixture/site/VERSION"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/pigeon-core/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/pigeon-mesh/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/pigeon-relay/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/pigeon-client/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/pigeon-cli/Cargo.toml"
printf '0.1.0\n' > "$fixture/Pigeon/PigeonClientSDK/VERSION"
printf '[project]\nversion = "0.1.0"\n' > "$fixture/sdks/python/pyproject.toml"
printf 'baseline\n' > "$fixture/Pigeon/Pigeon/Core/Session/Example.swift"

git -C "$fixture" init -q
git -C "$fixture" config user.email release-test@pigeon.invalid
git -C "$fixture" config user.name "Pigeon release test"
git -C "$fixture" add .
git -C "$fixture" commit -qm baseline

printf 'changed\n' > "$fixture/Pigeon/Pigeon/Core/Session/Example.swift"
if bash "$fixture/.github/scripts/check-version-bumps.sh" HEAD >/dev/null 2>&1; then
  echo "error: nested iOS source change passed without a version bump" >&2
  exit 1
fi
git -C "$fixture" checkout -q -- Pigeon

# Changes one file and compares the components the check then asks to bump.
expect_bumps() {
  local path="$1" expected="$2" actual
  mkdir -p "$(dirname "$fixture/$path")"
  printf 'changed\n' >> "$fixture/$path"
  git -C "$fixture" add .
  actual="$({ bash "$fixture/.github/scripts/check-version-bumps.sh" HEAD 2>&1 || true; } |
    sed -nE 's/^error: (.*) changed without.*/\1/p' | paste -sd, -)"
  git -C "$fixture" reset -q --hard HEAD
  [[ "$actual" == "$expected" ]] || {
    echo "error: a change to $path asked to bump '$actual', expected '$expected'" >&2
    exit 1
  }
}

expect_bumps Pigeon/PigeonNotificationService/NotificationService.swift "iOS app"
expect_bumps Pigeon/PigeonShareExtension/ShareViewController.swift "iOS app"
expect_bumps Pigeon/Shared/MailboxSpool.swift "iOS app"
expect_bumps Pigeon/PigeonFFI/Sources/PigeonFFI/PigeonCore.swift "iOS app"
expect_bumps pigeon-ffi/src/client.rs "iOS app,PigeonClientSDK,pigeonwire"
expect_bumps pigeon-ffi/src/sdk/mod.rs "PigeonClientSDK,pigeonwire"
expect_bumps pigeon-client/src/route/mod.rs "pigeon-client,PigeonClientSDK,pigeonwire"
expect_bumps pigeon-cli/src/main.rs "pigeon-cli"
expect_bumps Pigeon/PigeonClientSDK/Sources/PigeonClientSDK/Host.swift "PigeonClientSDK"
expect_bumps sdks/python/src/pigeon/__init__.py "pigeonwire"
expect_bumps sdks/python/pyproject.toml "pigeonwire"
expect_bumps pigeon-ffi/Cargo.toml ""
expect_bumps pigeon-client/README.md ""
