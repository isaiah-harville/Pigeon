#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."

declared_version() {
  sed -nE 's/^version = "([^"]+)"$/\1/p' "$1" | head -n 1
}

rust=crates/pigeon-client/Cargo.toml
python=sdks/python/pyproject.toml
version="$(declared_version "$rust")"

if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: $rust must hold a version such as 3.1.0, found '$version'. SwiftPM, PyPI, and crates.io write other forms differently." >&2
  exit 1
fi
if [[ "$(declared_version "$python")" != "$version" ]]; then
  echo "error: $python has version $(declared_version "$python"), but $rust has $version. The SDKs share one version. Set both, then run \`cargo metadata\` and \`uv lock --directory sdks/python\` to update the lockfiles." >&2
  exit 1
fi
last_app_tag=2.4.0
if [[ "$version" == "$last_app_tag" || "$(printf '%s\n' "$version" "$last_app_tag" | sort -V | tail -n 1)" != "$version" ]]; then
  echo "error: the SDK version $version is not above $last_app_tag. Swift Package Manager reads the app's old tags, up to v$last_app_tag, as SDK versions." >&2
  exit 1
fi
printf '%s\n' "$version"
