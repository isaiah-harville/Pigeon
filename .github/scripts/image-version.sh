#!/usr/bin/env bash
# Prints the image version and whether it changed since a revision, as
# GitHub Actions step outputs. The version file is a Cargo.toml (its first
# `version = "..."` line) or a plain VERSION file.
#
# Usage: image-version.sh <version-file> [before-revision]
set -euo pipefail

cd "$(dirname "$0")/../.."

version_file="${1:?usage: image-version.sh <version-file> [before-revision]}"
before_revision="${2:-}"

read_version() {
  case "$version_file" in
    *Cargo.toml) sed -nE 's/^version = "([^"]+)"$/\1/p' | head -n 1 ;;
    *) tr -d '[:space:]' ;;
  esac
}

current_version="$(read_version < "$version_file")"
publish_version=false

if [[ -z "$before_revision" || "$before_revision" =~ ^0+$ ]]; then
  publish_version=true
else
  git rev-parse --quiet --verify "$before_revision^{commit}" > /dev/null || {
    echo "error: revision $before_revision is not in this checkout. Check out with fetch-depth: 0." >&2
    exit 1
  }
  previous_version=""
  if git cat-file -e "$before_revision:$version_file" 2> /dev/null; then
    previous_version="$(git show "$before_revision:$version_file" | read_version)"
  fi
  [[ "$previous_version" != "$current_version" ]] && publish_version=true
fi

printf 'version=%s\npublish_version=%s\n' "$current_version" "$publish_version"
