#!/usr/bin/env bash
# Packages the Swift messaging SDK for distribution, from the XCFramework that
# `crates/pigeon-ffi/build-xcframework.sh` built with the size-tuned `sdk`
# Cargo profile. Writes to target/sdk-dist/:
#
#   PigeonClientSDKBindings.xcframework.zip         the release asset
#   PigeonClientSDKBindings.xcframework.zip.sha256  its SwiftPM checksum
#   PigeonClientSDK/                                the Swift package hosts add:
#     the facade, the generated bindings, LICENSE, README.md, and a
#     Package.swift whose binaryTarget downloads the zip from the GitHub
#     release `sdk-v<version>`, with <version> from sdks/swift/VERSION.
#
# Before it finishes, it builds a copy of that package against the local zip,
# so a zip or source set that does not compile fails here. It publishes
# nothing. See docs/RELEASING.md.
#
# Usage: scripts/package-sdk.sh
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

version="$(tr -d '[:space:]' < "$package/VERSION")"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "error: $package/VERSION must hold a semantic version such as 0.1.0, found '$version'." >&2
  exit 1
fi
repository="${PIGEON_SDK_REPOSITORY:-https://github.com/isaiah-harville/Pigeon}"
asset=PigeonClientSDKBindings.xcframework.zip
url="$repository/releases/download/sdk-v$version/$asset"

dist=target/sdk-dist
rm -rf "$dist"
mkdir -p "$dist"
echo "==> Zipping $framework"
ditto -c -k --sequesterRsrc --keepParent "$framework" "$dist/$asset"
checksum="$(swift package compute-checksum "$dist/$asset")"
echo "$checksum" > "$dist/$asset.sha256"

write_manifest() {
  local binary_target="$1"
  cat <<EOF
// swift-tools-version: 6.2
// SPDX-License-Identifier: MPL-2.0
import PackageDescription

let package = Package(
  name: "PigeonClientSDK",
  platforms: [
    .iOS(.v26),
    .macOS(.v26),
  ],
  products: [
    .library(name: "PigeonClientSDK", targets: ["PigeonClientSDK"]),
    .library(name: "PigeonCloudHistory", targets: ["PigeonCloudHistory"]),
  ],
  targets: [
    $binary_target,
    .target(
      name: "PigeonClientSDK",
      dependencies: ["PigeonClientSDKBindings"],
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ],
      linkerSettings: [
        .linkedLibrary("sqlite3")
      ]
    ),
    .target(
      name: "PigeonCloudHistory",
      dependencies: ["PigeonClientSDK"],
      swiftSettings: [
        .swiftLanguageMode(.v6)
      ]
    ),
  ]
)
EOF
}

echo "==> Assembling the PigeonClientSDK $version package"
out="$dist/PigeonClientSDK"
mkdir -p "$out/Sources"
cp -R "$package/Sources/PigeonClientSDK" "$package/Sources/PigeonCloudHistory" "$out/Sources/"
cp "$package/LICENSE" "$package/README.md" "$package/VERSION" "$out/"
write_manifest ".binaryTarget(
      name: \"PigeonClientSDKBindings\",
      url: \"$url\",
      checksum: \"$checksum\")" > "$out/Package.swift"

echo "==> Building the package against the local zip"
check="$(mktemp -d)"
trap 'rm -rf "$check"' EXIT
cp -R "$out/Sources" "$check/"
cp "$dist/$asset" "$check/"
write_manifest ".binaryTarget(name: \"PigeonClientSDKBindings\", path: \"$asset\")" \
  > "$check/Package.swift"
swift build --package-path "$check" --scratch-path "$check/.build"

echo "==> PigeonClientSDK $version"
echo "    asset:    $dist/$asset"
echo "    checksum: $checksum"
echo "    url:      $url"
echo "    package:  $out"
