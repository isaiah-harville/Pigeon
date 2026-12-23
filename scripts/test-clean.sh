#!/usr/bin/env bash
# Tests scripts/clean.sh on a throwaway repository with two worktrees.
set -euo pipefail

script="$(cd "$(dirname "$0")" && pwd)/clean.sh"
fixture="$(cd "$(mktemp -d)" && pwd -P)"
builder=""
trap '[[ -z "$builder" ]] || { kill "$builder" && wait "$builder"; } 2>/dev/null || true; rm -rf "$fixture"' EXIT

repo="$fixture/repo"
nested="$repo/nested"
export PIGEON_DERIVED_DATA="$fixture/derived"

fail() {
  echo "error: scripts/clean.sh: $*" >&2
  exit 1
}
kept() { [[ -e "$1" ]] || fail "$2: $1 was deleted"; }
gone() { [[ ! -e "$1" ]] || fail "$2: $1 is still there"; }

derived() {
  mkdir -p "$PIGEON_DERIVED_DATA/$1"
  [[ -z "$2" ]] || cat >"$PIGEON_DERIVED_DATA/$1/info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>WorkspacePath</key><string>$2</string></dict></plist>
PLIST
}

build_output() {
  mkdir -p "$repo/target" "$nested/target" "$repo/sdks/swift/.build" "$repo/apps/ios/Pigeon.xcodeproj"
  touch "$repo/target/.rustc_info.json" "$nested/target/CACHEDIR.TAG" "$repo/source.rs"
  derived Pigeon-current "$repo/apps/ios/Pigeon.xcodeproj"
  derived Pigeon-orphan "$fixture/deleted/apps/ios/Pigeon.xcodeproj"
  derived Pigeon-unknown ""
  derived Pigeon-other "$fixture/deleted/Other.xcodeproj"
  derived Other-orphan "$fixture/deleted/Other.xcodeproj"
}

export GIT_CONFIG_GLOBAL=/dev/null
git init -q "$repo"
git -C "$repo" -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m init
mkdir "$repo/scripts"
cp "$script" "$repo/scripts/clean.sh"
git -C "$repo" worktree add -q "$nested"
clean() { bash "$repo/scripts/clean.sh" "$@" >"$fixture/out" 2>&1; }

build_output
clean --dry-run || fail "--dry-run failed: $(cat "$fixture/out")"
kept "$repo/target" "--dry-run"
grep -q "$repo/target" "$fixture/out" || fail "--dry-run does not list target"

clean --before-build 0 || fail "--before-build failed: $(cat "$fixture/out")"
kept "$repo/target" "--before-build under the limit"
kept "$nested/target" "--before-build"
PIGEON_TARGET_LIMIT_GB=-1 clean --before-build 0 || fail "--before-build failed: $(cat "$fixture/out")"
gone "$repo/target" "--before-build over the limit"
kept "$nested/target" "--before-build over the limit in another worktree"
if clean --before-build 99999999; then fail "a full disk does not stop the build"; fi
grep -q "needs 99999999 GB" "$fixture/out" || fail "a full disk is not named"

build_output
(cd "$nested" && exec bash -c 'sleep 60; :') &
builder=$!
sleep 1
clean || fail "clean failed: $(cat "$fixture/out")"
kept "$nested/target" "a running build"
gone "$repo/target" "a worktree that holds a building one"
gone "$repo/sdks/swift/.build" "clean"
kept "$repo/source.rs" "clean"

kept "$PIGEON_DERIVED_DATA/Pigeon-unknown" "DerivedData that names no project"
kept "$PIGEON_DERIVED_DATA/Pigeon-other" "DerivedData of another project"
kept "$PIGEON_DERIVED_DATA/Other-orphan" "DerivedData of another project"
if command -v plutil >/dev/null 2>&1; then
  gone "$PIGEON_DERIVED_DATA/Pigeon-orphan" "DerivedData of a deleted worktree"
fi
echo "ok: scripts/clean.sh deletes only build output that nothing is using"
