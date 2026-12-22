#!/usr/bin/env bash
# Rebuilds a fixture of EngineUpgradeTests: what a released app has on disk
# after chatting over a real relay. It unpacks that release into a temporary
# directory, builds it, adds the writer in scripts/released-state to its live
# relay tests, and runs only that. The people are made up and their keys are
# generated for the run, so the fixture holds nobody's data.
#
# Needs what that release's scripts/live-relay-test.sh needs.
#
# Usage: scripts/write-released-state.sh <git ref> <version>
#   scripts/write-released-state.sh v2.4.0 2.4.0
#   scripts/write-released-state.sh ac780280 2.5
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: scripts/write-released-state.sh <git ref> <version>, for example v2.4.0 2.4.0" >&2
  exit 2
fi
ref=$1
version=$2
cd "$(dirname "$0")/.."
root=$(pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/app" "$work/out"
git archive "$ref" | tar -x -C "$work/app"

writer="$root/scripts/released-state/LiveRelayTests+ReleasedState.swift"
cd "$work/app"
if [[ -d Pigeon/PigeonTests ]]; then
  cp "$writer" Pigeon/PigeonTests/
  bash pigeon-ffi/build-xcframework.sh
else
  sed -e '/setChatUsesBluetooth/d' -e 's/memberIdentities/members/' \
    -e 's/PigeonGroupState/ChatGroup/' -e 's/a\.pairwiseRelay\./a.pairwiseRelay?./' \
    "$writer" >"apps/ios/PigeonTests/$(basename "$writer")"
  bash crates/pigeon-ffi/build-xcframework.sh
fi
sed -i '' 's|PigeonTests/LiveRelayTests |PigeonTests/LiveRelayTests/testWriteReleasedState |' \
  scripts/live-relay-test.sh
TEST_RUNNER_PIGEON_RELEASED_STATE_DIR="$work/out" bash scripts/live-relay-test.sh

uv run --no-project python - "$work/out/alice.json" "$root/apps/ios/PigeonTests/Fixtures/app-$version" <<'PYTHON'
import base64
import json
import pathlib
import sys

source, target = sys.argv[1:]
state = json.loads(pathlib.Path(source).read_text())
core = state["files"].pop(state["file"] + ".core")
pathlib.Path(target + ".core").write_bytes(base64.b64decode(core))
pathlib.Path(target + ".json").write_text(json.dumps(state, indent=2, sort_keys=True) + "\n")
PYTHON
echo "==> wrote app-$version.json and app-$version.core"
