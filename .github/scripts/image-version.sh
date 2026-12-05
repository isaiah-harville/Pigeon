#!/usr/bin/env bash
# Prints the image version and whether its immutable tag still needs
# publishing, as GitHub Actions step outputs. The tag is published when the
# registry does not have it yet, so a run that was cancelled or failed before
# pushing is caught up by the next run on main, and an existing tag is never
# replaced. The version file is a Cargo.toml (its first `version = "..."`
# line) or a plain VERSION file. Needs `docker buildx` logged in to the
# registry.
#
# Usage: image-version.sh <version-file> <image>
set -euo pipefail

cd "$(dirname "$0")/../.."

version_file="${1:?usage: image-version.sh <version-file> <image>}"
image="${2:?usage: image-version.sh <version-file> <image>}"

case "$version_file" in
  *Cargo.toml) version="$(sed -nE 's/^version = "([^"]+)"$/\1/p' "$version_file" | head -n 1)" ;;
  *) version="$(tr -d '[:space:]' < "$version_file")" ;;
esac
[[ -n "$version" ]] || {
  echo "error: no version found in $version_file" >&2
  exit 1
}

publish_version=true
if docker buildx imagetools inspect "$image:v$version" > /dev/null 2>&1; then
  publish_version=false
fi

printf 'version=%s\npublish_version=%s\n' "$version" "$publish_version"
