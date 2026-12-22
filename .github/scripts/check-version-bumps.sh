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

require_bump "iOS app" Pigeon/VERSION \
  "Pigeon/Pigeon/Core/*" "Pigeon/Pigeon/Features/*" "Pigeon/Pigeon/PigeonApp.swift" \
  "Pigeon/Pigeon/Info.plist" "Pigeon/Pigeon.xcodeproj/*" \
  "Pigeon/PigeonNotificationService/*" "Pigeon/PigeonShareExtension/*" "Pigeon/Shared/*" \
  "Pigeon/PigeonFFI/Sources/*" "Pigeon/PigeonFFI/Package.swift" \
  "Pigeon/PigeonFFI/Package.resolved" "pigeon-ffi/src/+([!/]).rs"

require_bump "website" site/VERSION \
  "site/index.html" "site/privacy-policy/*" "site/support/*" "site/styles.css" \
  "site/assets/*" "site/deploy/*"

require_bump "pigeon-core" pigeon-core/Cargo.toml \
  "pigeon-core/src/*" "pigeon-core/tests/*" "pigeon-core/build.rs" \
  "pigeon-core/Cargo.toml" "pigeon-core/proto/*"

require_bump "pigeon-mesh" pigeon-mesh/Cargo.toml \
  "pigeon-mesh/src/*" "pigeon-mesh/tests/*" "pigeon-mesh/Cargo.toml"

require_bump "pigeon-relay" pigeon-relay/Cargo.toml \
  "pigeon-relay/src/*" "pigeon-relay/tests/*" "pigeon-relay/build.rs" \
  "pigeon-relay/Dockerfile" "pigeon-relay/Cargo.toml"

require_bump "pigeon-client" pigeon-client/Cargo.toml \
  "pigeon-client/src/*" "pigeon-client/Cargo.toml"

require_bump "pigeon-cli" pigeon-cli/Cargo.toml "pigeon-cli/src/*"

sdk_paths=("pigeon-client/src/*" "pigeon-client/Cargo.toml" "pigeon-ffi/src/*")

require_bump "PigeonClientSDK" Pigeon/PigeonClientSDK/VERSION \
  "Pigeon/PigeonClientSDK/Sources/*" "Pigeon/PigeonClientSDK/Package.swift" "${sdk_paths[@]}"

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
