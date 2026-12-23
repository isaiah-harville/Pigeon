#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."

git ls-files --stage -- Cargo.toml Cargo.lock rust-toolchain.toml crates |
  git hash-object --stdin
