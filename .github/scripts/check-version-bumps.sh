#!/usr/bin/env bash
set -euo pipefail
shopt -s extglob

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "usage: $0 <base-git-revision> [component]" >&2
  exit 2
fi

cd "$(dirname "$0")/../.."
base="$1"
only="${2:-}"
git cat-file -e "$base^{commit}" 2>/dev/null || {
  echo "error: base revision '$base' is unavailable; checkout full history" >&2
  exit 1
}

# Prints a tree with the base revision's files at their paths in the current
# layout, so a file that only moved, or whose only edit is an updated path, is
# not a change.
relocated_tree() {
  local map=.github/scripts/repository-layout.sed scratch tree file blob mode
  scratch="$(mktemp -d)"
  git ls-tree -r "$1" | LC_ALL=C sed -E -f "$map" |
    GIT_INDEX_FILE="$scratch/index" git update-index --index-info
  tree="$(GIT_INDEX_FILE="$scratch/index" git write-tree)"
  git diff --name-only --diff-filter=M "$tree" | while IFS= read -r file; do
    blob="$(git cat-file blob "$tree:$file" | LC_ALL=C sed -E -f "$map" | git hash-object -w --stdin)"
    mode="$(git ls-tree --format='%(objectmode)' "$tree" -- "$file")"
    printf '%s %s\t%s\n' "$mode" "$blob" "$file"
  done | GIT_INDEX_FILE="$scratch/index" git update-index --index-info
  GIT_INDEX_FILE="$scratch/index" git write-tree
  rm -r "$scratch"
}

base="$(relocated_tree "$base")"
changed_files="$(git diff --name-only "$base")"
failures=0
checked=0

version_changed() {
  local file="$1"
  local base_version current_version
  if [[ "$file" == *.toml ]]; then
    base_version="$(git show "$base:$file" 2>/dev/null | sed -nE 's/^version = "([^"]+)"$/\1/p' | head -n 1)"
    current_version="$(sed -nE 's/^version = "([^"]+)"$/\1/p' "$file" | head -n 1)"
    [[ "$base_version" != "$current_version" ]]
  else
    ! cmp -s <(git show "$base:$file" 2>/dev/null || true) "$file"
  fi
}

require_bump() {
  local component="$1"
  local version_file="$2"
  shift 2
  local file pattern changed=false

  [[ -z "$only" || "$only" == "$component" ]] || return 0
  checked=$((checked + 1))

  while IFS= read -r file; do
    for pattern in "$@"; do
      if [[ "$file" == $pattern ]]; then
        changed=true
        break 2
      fi
    done
  done <<< "$changed_files"

  if [[ "$changed" == true ]] && ! version_changed "$version_file"; then
    echo "error: $component changed without a version bump in $version_file" >&2
    failures=$((failures + 1))
  fi
}

sdk_paths=("crates/pigeon-client/src/*" "crates/pigeon-client/Cargo.toml" "crates/pigeon-ffi/src/*")

require_bump "iOS app" apps/ios/VERSION \
  "apps/ios/Pigeon/Core/*" "apps/ios/Pigeon/Features/*" "apps/ios/Pigeon/PigeonApp.swift" \
  "apps/ios/Pigeon/Info.plist" "apps/ios/Pigeon.xcodeproj/*" \
  "apps/ios/PigeonNotificationService/*" "apps/ios/PigeonShareExtension/*" "apps/ios/Shared/*" \
  "apps/ios/PigeonFFI/Sources/*" "apps/ios/PigeonFFI/Package.swift" \
  "apps/ios/PigeonFFI/Package.resolved" "sdks/swift/Sources/*" "${sdk_paths[@]}"

require_bump "website" site/VERSION \
  "site/index.html" "site/privacy-policy/*" "site/support/*" "site/styles.css" \
  "site/assets/*" "site/deploy/*"

require_bump "pigeon-core" crates/pigeon-core/Cargo.toml \
  "crates/pigeon-core/src/*" "crates/pigeon-core/tests/*" "crates/pigeon-core/build.rs" \
  "crates/pigeon-core/Cargo.toml" "crates/pigeon-core/proto/*"

require_bump "pigeon-mesh" crates/pigeon-mesh/Cargo.toml \
  "crates/pigeon-mesh/src/*" "crates/pigeon-mesh/tests/*" "crates/pigeon-mesh/Cargo.toml"

require_bump "pigeon-relay" crates/pigeon-relay/Cargo.toml \
  "crates/pigeon-relay/src/*" "crates/pigeon-relay/tests/*" "crates/pigeon-relay/build.rs" \
  "crates/pigeon-relay/Dockerfile" "crates/pigeon-relay/Cargo.toml"

require_bump "pigeon-client" crates/pigeon-client/Cargo.toml \
  "crates/pigeon-client/src/*" "crates/pigeon-client/Cargo.toml"

require_bump "pigeon-cli" crates/pigeon-cli/Cargo.toml "crates/pigeon-cli/src/*"

require_bump "PigeonClientSDK" sdks/swift/VERSION \
  "sdks/swift/Sources/*" "sdks/swift/Package.swift" "${sdk_paths[@]}"

require_bump "pigeonwire" sdks/python/pyproject.toml \
  "sdks/python/src/*" "sdks/python/pyproject.toml" "${sdk_paths[@]}"

if ((checked == 0)); then
  echo "error: unknown component '$only'" >&2
  exit 2
fi

if ((failures > 0)); then
  echo "Bump each listed component using semantic versioning." >&2
  exit 1
fi

echo "Every changed component includes a version bump."
