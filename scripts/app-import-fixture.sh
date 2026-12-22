#!/usr/bin/env bash
# Rewrites the fixture of real app state that pigeon-client's import tests
# read (crates/pigeon-client/src/client/tests/app_state.json): two sessions of
# the iOS app chat on a simulator, and the test writes what each keeps. Run it
# when the app's stored state changes shape. The simulator is made for this run
# and deleted afterwards.
#
# Needs macOS with Xcode. Build the XCFramework first:
#   bash crates/pigeon-ffi/build-xcframework.sh
#
# Usage: scripts/app-import-fixture.sh
# Environment:
#   PIGEON_LIVE_DEVICE_TYPE  simulator device type (default iPhone 17 Pro)
set -euo pipefail

cd "$(dirname "$0")/.."
fixture="$(pwd)/crates/pigeon-client/src/client/tests/app_state.json"

if [[ ! -d apps/ios/PigeonFFI/PigeonFFIBindings.xcframework ]]; then
  echo "error: the XCFramework is missing. Run bash crates/pigeon-ffi/build-xcframework.sh first." >&2
  exit 2
fi

device_type=${PIGEON_LIVE_DEVICE_TYPE:-com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro}
simulator=$(xcrun simctl create "Pigeon import fixture $$" "$device_type")
trap 'xcrun simctl shutdown "$simulator" 2>/dev/null || true; xcrun simctl delete "$simulator"' EXIT

TEST_RUNNER_PIGEON_IMPORT_FIXTURE="$fixture" PIGEON_SKIP_FFI_BUILD=1 \
  xcodebuild test -project apps/ios/Pigeon.xcodeproj -scheme Pigeon \
  -destination "id=$simulator" ARCHS=arm64 -parallel-testing-enabled NO \
  -only-testing:PigeonTests/PairwiseRelayIntegrationTests/testWriteTheImportFixture
echo "==> wrote $fixture"
