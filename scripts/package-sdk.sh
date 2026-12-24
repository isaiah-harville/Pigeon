#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != Darwin ]]; then
  echo "error: packaging the SDK needs macOS with Xcode." >&2
  exit 2
fi

package=sdks/swift
framework="$package/PigeonClientSDKBindings.xcframework"
generated="$package/Sources/PigeonClientSDK/Generated"
if [[ ! -d "$framework" || ! -d "$generated" ]]; then
  echo "error: $framework or $generated is missing. Run \`bash crates/pigeon-ffi/build-xcframework.sh\` first." >&2
  exit 1
fi
(cd "$package" && shasum -a 256 -c --quiet PigeonClientSDKBindings.sha256) || {
  echo "error: the built SDK does not match $package/PigeonClientSDKBindings.sha256. Rebuild it with \`bash crates/pigeon-ffi/build-xcframework.sh\` from this commit." >&2
  exit 1
}

dist=target/sdk-dist
asset="$dist/PigeonClientSDKBindings.xcframework.zip"
rm -rf "$dist"
mkdir -p "$dist"
echo "==> Zipping $framework"
ditto -c -k --sequesterRsrc --keepParent "$framework" "$asset"
swift package compute-checksum "$asset" >"$asset.sha256"
cp -R "$generated" "$dist/Generated"

echo "==> PigeonClientSDK"
echo "    asset:    $asset"
echo "    checksum: $(<"$asset.sha256")"
echo "    bindings: $dist/Generated"
