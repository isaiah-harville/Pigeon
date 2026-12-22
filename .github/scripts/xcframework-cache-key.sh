#!/usr/bin/env bash
# Prints a hash of every tracked file that can change the output of
# crates/pigeon-ffi/build-xcframework.sh: all workspace crates
# (crates/pigeon-core/proto included), the root manifest, the lockfile, and the
# pinned toolchain. It takes every crate instead of listing pigeon-ffi's
# dependencies, so a new dependency cannot be missed.
#
# Usage: xcframework-cache-key.sh
set -euo pipefail

cd "$(dirname "$0")/../.."

git ls-files --stage -- Cargo.toml Cargo.lock rust-toolchain.toml crates |
  git hash-object --stdin
