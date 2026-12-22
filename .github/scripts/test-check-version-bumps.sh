#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p \
  "$fixture/.github/scripts" \
  "$fixture/apps/ios/Pigeon/Core/Session" \
  "$fixture/site" \
  "$fixture/crates/pigeon-core/src" \
  "$fixture/crates/pigeon-mesh/src" \
  "$fixture/crates/pigeon-relay/src" \
  "$fixture/crates/pigeon-client" \
  "$fixture/crates/pigeon-cli" \
  "$fixture/sdks/swift" \
  "$fixture/sdks/python"
cp "$repo_root/.github/scripts/"{check-version-bumps.sh,repository-layout.sed} "$fixture/.github/scripts/"

printf '1.2.0\n' > "$fixture/apps/ios/VERSION"
printf '0.1.0\n' > "$fixture/site/VERSION"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/crates/pigeon-core/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/crates/pigeon-mesh/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/crates/pigeon-relay/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/crates/pigeon-client/Cargo.toml"
printf '[package]\nversion = "0.1.0"\n' > "$fixture/crates/pigeon-cli/Cargo.toml"
printf '0.1.0\n' > "$fixture/sdks/swift/VERSION"
printf '[project]\nversion = "0.1.0"\n' > "$fixture/sdks/python/pyproject.toml"
printf 'baseline\n' > "$fixture/apps/ios/Pigeon/Core/Session/Example.swift"

git -C "$fixture" init -q
git -C "$fixture" config user.email release-test@pigeon.invalid
git -C "$fixture" config user.name "Pigeon release test"
git -C "$fixture" add .
git -C "$fixture" commit -qm baseline

printf 'changed\n' > "$fixture/apps/ios/Pigeon/Core/Session/Example.swift"
if bash "$fixture/.github/scripts/check-version-bumps.sh" HEAD >/dev/null 2>&1; then
  echo "error: nested iOS source change passed without a version bump" >&2
  exit 1
fi
git -C "$fixture" checkout -q -- apps/ios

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

expect_bumps apps/ios/PigeonNotificationService/NotificationService.swift "iOS app"
expect_bumps apps/ios/PigeonShareExtension/ShareViewController.swift "iOS app"
expect_bumps apps/ios/Shared/MailboxSpool.swift "iOS app"
expect_bumps apps/ios/PigeonFFI/Sources/PigeonFFI/PigeonCore.swift "iOS app"
expect_bumps crates/pigeon-ffi/src/client.rs "iOS app,PigeonClientSDK,pigeonwire"
expect_bumps crates/pigeon-ffi/src/sdk/mod.rs "iOS app,PigeonClientSDK,pigeonwire"
expect_bumps crates/pigeon-client/src/route/mod.rs "iOS app,pigeon-client,PigeonClientSDK,pigeonwire"
expect_bumps crates/pigeon-cli/src/main.rs "pigeon-cli"
expect_bumps sdks/swift/Sources/PigeonClientSDK/Host.swift "iOS app,PigeonClientSDK"
expect_bumps sdks/python/src/pigeon/__init__.py "pigeonwire"
expect_bumps sdks/python/pyproject.toml "pigeonwire"
expect_bumps crates/pigeon-ffi/Cargo.toml ""
expect_bumps crates/pigeon-client/README.md ""

# The rest starts from the layout before the crates/, apps/ios/, and sdks/ move.
old="$fixture/old"
git init -q "$old"
mkdir -p "$old/.github"
cp -R "$fixture/.github/scripts" "$old/.github/"
git -C "$old" config user.email release-test@pigeon.invalid
git -C "$old" config user.name "Pigeon release test"

write_old() {
  mkdir -p "$(dirname "$old/$1")"
  printf "$2" > "$old/$1"
}
for crate in core mesh relay client cli; do
  write_old "pigeon-$crate/Cargo.toml" '[package]\nversion = "0.1.0"\n'
  write_old "pigeon-$crate/src/lib.rs" "//! See \`pigeon-core/proto/\`.\n// $crate\n"
done
write_old pigeon-relay/src/corpus.rs 'join("../proto/relay")\n'
write_old pigeon-relay/Dockerfile 'source=pigeon-relay,target=/src/pigeon-relay,readonly\n'
write_old Pigeon/VERSION '1.2.0\n'
write_old Pigeon/Pigeon/Core/Example.swift 'let example = 1\n'
write_old Pigeon/PigeonClientSDK/VERSION '0.1.0\n'
write_old Pigeon/PigeonClientSDK/Sources/PigeonClientSDK/Host.swift 'let host = 1\n'
write_old site/VERSION '0.1.0\n'
write_old sdks/python/pyproject.toml '[project]\nversion = "0.1.0"\n'
git -C "$old" add .
git -C "$old" commit -qm "before the move"
before_move="$(git -C "$old" rev-parse HEAD)"

(
  cd "$old"
  mkdir -p apps crates
  git mv Pigeon apps/ios
  git mv apps/ios/PigeonClientSDK sdks/swift
  for crate in core mesh relay client cli; do git mv "pigeon-$crate" crates/; done
)
expect_bumps_since_move() {
  local name="$1" expected="$2" actual
  git -C "$old" add .
  actual="$({ bash "$old/.github/scripts/check-version-bumps.sh" "$before_move" 2>&1 || true; } |
    sed -nE 's/^error: (.*) changed without.*/\1/p; s/^Every changed.*/none/p' | paste -sd, -)"
  [[ "$actual" == "$expected" ]] || {
    echo "error: $name asked to bump '$actual', expected '$expected'" >&2
    exit 1
  }
}
expect_bumps_since_move "a pure move" "none"

for crate in core mesh relay client cli; do
  printf "//! See \`crates/pigeon-core/proto/\`.\n// $crate\n" > "$old/crates/pigeon-$crate/src/lib.rs"
done
printf 'join("../../proto/relay")\n' > "$old/crates/pigeon-relay/src/corpus.rs"
printf 'source=crates/pigeon-relay,target=/src/crates/pigeon-relay,readonly\n' \
  > "$old/crates/pigeon-relay/Dockerfile"
expect_bumps_since_move "a move that updates paths" "none"

printf 'EXPOSE 1\n' >> "$old/crates/pigeon-relay/Dockerfile"
expect_bumps_since_move "a change made after the move" "pigeon-relay"
printf 'let host = 2\n' > "$old/sdks/swift/Sources/PigeonClientSDK/Host.swift"
rm "$old/apps/ios/Pigeon/Core/Example.swift"
printf 'pub fn added() {}\n' > "$old/crates/pigeon-mesh/src/added.rs"
expect_bumps_since_move "changed, deleted, and added files" \
  "iOS app,pigeon-mesh,pigeon-relay,PigeonClientSDK"

for crate in mesh relay; do
  printf '[package]\nversion = "0.2.0"\n' > "$old/crates/pigeon-$crate/Cargo.toml"
done
printf '1.3.0\n' > "$old/apps/ios/VERSION"
printf '0.2.0\n' > "$old/sdks/swift/VERSION"
expect_bumps_since_move "bumps after the move" "none"
