#!/usr/bin/env bash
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
  if [[ -d apps/ios/Pigeon/Core/Engine ]]; then
    engine=(-e 's/relay?\.linkState/relayLinkState/'
      -e 's/try launch(/try await launch(/' -e 's/try a\.attachStore/try await a.attachStore/'
      -e 's/= SessionManager($/= liveSession(/'
      -e 's/InMemoryKeyStore(seed: seed)))$/InMemoryKeyStore(seed: seed)), scopedKeySeed: seed)/'
      -e 's/a\.pairwiseRelay\.disconnect()/await setOnline(false, a)/'
      -e '/a\.relay?\.setEnabled/d' -e '/a\.group.*Relay\.disconnect/d'
      -e 's/^    alice = nil$/    a.releaseEngine()/')
  else
    engine=(-e 's/a\.pairwiseRelay\./a.pairwiseRelay?./')
  fi
  sed -e '/setChatUsesBluetooth/d' -e 's/memberIdentities/members/' \
    -e 's/PigeonGroupState/ChatGroup/' "${engine[@]}" \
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
core = state["files"].pop(state["file"] + ".core", None)
if core is not None:
    pathlib.Path(target + ".core").write_bytes(base64.b64decode(core))
pathlib.Path(target + ".json").write_text(json.dumps(state, indent=2, sort_keys=True) + "\n")
PYTHON
echo "==> wrote the app-$version fixture"
