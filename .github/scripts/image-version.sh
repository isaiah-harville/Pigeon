#!/usr/bin/env bash
# Prints the image version and whether its immutable tag still needs
# publishing, as GitHub Actions step outputs. The tag is published when the
# registry does not have it yet, so a run that was cancelled or failed before
# pushing is caught up by the next run on main, and an existing tag is never
# replaced. Fails when the tag exists but the component changed after the
# commit that published it, because that change would reach only `latest`.
# The version file is a Cargo.toml (its first `version = "..."` line) or a
# plain VERSION file. The component is a name in check-version-bumps.sh. Needs
# full Git history, jq, and `docker buildx` logged in to the registry.
#
# Usage: image-version.sh <component> <version-file> <image>
set -euo pipefail

cd "$(dirname "$0")/../.."

usage="usage: image-version.sh <component> <version-file> <image>"
component="${1:?$usage}"
version_file="${2:?$usage}"
image="${3:?$usage}"

case "$version_file" in
  *Cargo.toml) version="$(sed -nE 's/^version = "([^"]+)"$/\1/p' "$version_file" | head -n 1)" ;;
  *) version="$(tr -d '[:space:]' < "$version_file")" ;;
esac
[[ -n "$version" ]] || {
  echo "error: no version found in $version_file" >&2
  exit 1
}

tag="$image:v$version"
errors="$(mktemp)"
trap 'rm -f "$errors"' EXIT
if published="$(docker buildx imagetools inspect "$tag" --format '{{json .Image}}' 2> "$errors")"; then
  publish_version=false
  revision="$(jq -r 'first(.. | objects | .["org.opencontainers.image.revision"] // empty)' <<< "$published")"
  [[ -n "$revision" ]] || {
    echo "error: $tag has no org.opencontainers.image.revision label, so its commit is unknown. Bump the version in $version_file." >&2
    exit 1
  }
  bash .github/scripts/check-version-bumps.sh "$revision" "$component" >&2 || {
    echo "error: $tag was published from $revision and is never replaced, so later $component changes have no versioned image. Bump the version in $version_file in a new pull request." >&2
    exit 1
  }
elif grep -qF "$tag: not found" "$errors"; then
  publish_version=true
else
  echo "error: could not look up $tag: $(cat "$errors")" >&2
  exit 1
fi

printf 'version=%s\npublish_version=%s\n' "$version" "$publish_version"
