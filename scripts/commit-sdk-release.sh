#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: scripts/commit-sdk-release.sh <clean-clone> <sdk-dist>" >&2
  exit 2
fi
clone="$(cd "$1" && pwd -P)"
dist="$(cd "$2" && pwd -P)"
cd "$clone"

die() {
  echo "error: $*" >&2
  exit 1
}

[[ -z "$(git status --porcelain)" ]] || die "$clone has uncommitted changes. Use a fresh clone."

version="$(.github/scripts/sdk-version.sh)"
asset=PigeonClientSDKBindings.xcframework.zip
checksum="$(shasum -a 256 "$dist/$asset" | cut -d ' ' -f 1)"
[[ "$checksum" == "$(<"$dist/$asset.sha256")" ]] ||
  die "$dist/$asset has the checksum $checksum, but $asset.sha256 says $(<"$dist/$asset.sha256"). Package the SDK again."

generated=sdks/swift/Sources/PigeonClientSDK/Generated
rm -rf "$generated"
cp -R "$dist/Generated" "$generated"
diff <(cd sdks/swift && find Sources/PigeonClientSDK/Generated ! -type d -exec shasum -a 256 {} + | LC_ALL=C sort) \
  <(grep ' Sources/' sdks/swift/PigeonClientSDKBindings.sha256 | LC_ALL=C sort) ||
  die "the generated Swift bindings are not the ones that sdks/swift/PigeonClientSDKBindings.sha256 names at $(git rev-parse HEAD). Package the SDK from that commit."

url="https://github.com/isaiah-harville/Pigeon/releases/download/v$version/$asset"
url="$url" checksum="$checksum" perl -0pi -e '
  s{path: sdk \+ "PigeonClientSDKBindings\.xcframework"}{url: "$ENV{url}",\n      checksum: "$ENV{checksum}"} == 1
    or die "error: Package.swift does not name the local XCFramework once.\n"
' Package.swift

source_commit="$(git rev-parse HEAD)"
git add Package.swift
git add --force "$generated"
git commit --quiet -m "chore(sdk): release $version" \
  -m "The Swift bindings and the XCFramework checksum, built from $source_commit."
echo "==> $(git rev-parse HEAD) releases PigeonClientSDK $version, checksum $checksum"
