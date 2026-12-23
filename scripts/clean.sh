#!/usr/bin/env bash
# Frees the disk space Pigeon's builds use. It deletes only what a build makes
# again: `target`, SwiftPM's `.build`, Xcode's DerivedData for Pigeon, and the
# simulators an interrupted test left behind. It covers every git worktree of
# this repository and skips one that a build is running in.
#
# Usage: scripts/clean.sh [--dry-run]
#        scripts/clean.sh --before-build <GB>
#
# --before-build is what scripts/check.sh runs first. It deletes only what
# deleted worktrees left, and this worktree's `target` once it passes
# PIGEON_TARGET_LIMIT_GB (30). Then it fails unless <GB> are free.
set -euo pipefail

usage() {
  echo "usage: scripts/clean.sh [--dry-run | --before-build <GB>]" >&2
  exit 2
}

mode=all
needed_gb=0
case "${1:-}" in
  "") [[ $# -eq 0 ]] || usage ;;
  --dry-run) [[ $# -eq 1 ]] || usage; mode=dry-run ;;
  --before-build)
    [[ $# -eq 2 && "$2" =~ ^[0-9]+$ ]] || usage
    mode=before-build
    needed_gb=$2
    ;;
  *) usage ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd -P)"
derived_data="${PIGEON_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData}"
target_limit_gb="${PIGEON_TARGET_LIMIT_GB:-30}"
caller=$PPID
cd /

freed_kb=0

size_kb() { du -sk "$1" 2>/dev/null | cut -f1; }

in_gb() { awk -v kb="$1" 'BEGIN { printf "%.1f GB", kb / 1048576 }'; }

free_gb() { df -Pk "$root" | awk 'NR == 2 { print int($4 / 1048576) }'; }

remove() {
  local path=$1 kb
  [[ -d "$path" && ! -L "$path" ]] || return 0
  kb="$(size_kb "$path")" || true
  if [[ "$mode" != dry-run ]]; then
    rm -rf "$path"
  fi
  freed_kb=$((freed_kb + ${kb:-0}))
  echo "  $(in_gb "${kb:-0}")  $path"
}

if ! command -v lsof >/dev/null 2>&1; then
  echo "error: lsof is missing, so running builds can't be found. Install it, then rerun." >&2
  exit 1
fi

# The directories that build tools and scripts run in, one per line.
building="$(
  lsof -a -d cwd -c cargo -c rustc -c clippy -c swift -c xcodebuild -c bash -c sh -c uv \
    -c python -c pigeon -Fpn 2>/dev/null |
    awk -v caller="$caller" '/^p/ { pid = substr($0, 2) } /^n/ && pid != caller { print substr($0, 2) }'
)" || true

worktrees="$(
  git -C "$root" worktree list --porcelain | sed -n 's/^worktree //p' |
    while IFS= read -r tree; do
      [[ ! -d "$tree" ]] || (cd "$tree" && pwd -P)
    done
)"

# The innermost worktree that holds a path, as one worktree can hold others.
worktree_of() {
  local tree found=""
  while IFS= read -r tree; do
    if [[ "$1" == "$tree" || "$1" == "$tree"/* ]] && ((${#tree} > ${#found})); then
      found=$tree
    fi
  done <<<"$worktrees"
  echo "$found"
}

is_building() {
  local line
  while IFS= read -r line; do
    [[ "$(worktree_of "$line")" == "$1" ]] && return 0
  done <<<"$building"
  return 1
}

# Cargo tags only a target directory that it created itself.
is_cargo_target() {
  [[ -f "$1/CACHEDIR.TAG" || -f "$1/.rustc_info.json" ]]
}

clean_worktree() {
  local tree=$1 build
  if is_building "$tree"; then
    echo "  skipped, a build is running: $tree"
    return
  fi
  if is_cargo_target "$tree/target"; then
    remove "$tree/target"
  fi
  for build in "$tree/sdks/swift/.build" "$tree/apps/ios/PigeonFFI/.build"; do
    remove "$build"
  done
}

is_our_project() {
  [[ -n "$(worktree_of "$(cd "$1" && pwd -P)")" ]]
}

clean_derived_data() {
  local folder project
  for folder in "$derived_data"/Pigeon-*; do
    [[ -f "$folder/info.plist" ]] || continue
    project="$(plutil -extract WorkspacePath raw -o - "$folder/info.plist" 2>/dev/null)" || continue
    [[ "$project" == /*/Pigeon.xcodeproj ]] || continue
    if [[ ! -e "$project" ]]; then
      remove "$folder"
    elif [[ "$mode" != before-build ]] && is_our_project "$project"; then
      if pgrep -x 'Xcode|xcodebuild' >/dev/null; then
        echo "  skipped, Xcode is running: $folder"
      else
        remove "$folder"
      fi
    fi
  done
}

clean_simulators() {
  local id
  xcrun simctl list devices 2>/dev/null |
    sed -nE 's/^ *Pigeon (live relay|system trust) test \(([0-9A-F-]{36})\) \(Shutdown\).*/\2/p' |
    while IFS= read -r id; do
      [[ "$mode" == dry-run ]] || xcrun simctl delete "$id"
      echo "  simulator left by an interrupted test: $id"
    done
}

[[ "$mode" == dry-run ]] && echo "Would delete:" || echo "Deleting build output:"

if command -v plutil >/dev/null 2>&1; then
  clean_derived_data
fi

if [[ "$mode" == before-build ]]; then
  if is_cargo_target "$root/target" && ! is_building "$root" &&
    (($(size_kb "$root/target") > target_limit_gb * 1048576)); then
    remove "$root/target"
  fi
else
  while IFS= read -r tree; do
    clean_worktree "$tree"
  done <<<"$worktrees"
  if command -v xcrun >/dev/null 2>&1; then
    clean_simulators
  fi
fi

echo "Total: $(in_gb "$freed_kb"). Free now: $(free_gb) GB."

if (($(free_gb) < needed_gb)); then
  echo "error: this build needs $needed_gb GB of free disk space and $(free_gb) GB is free. Run scripts/clean.sh, or free space elsewhere, then rerun." >&2
  exit 1
fi
