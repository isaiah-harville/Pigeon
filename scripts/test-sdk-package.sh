#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

usage="usage: scripts/test-sdk-package.sh [version of a draft or published release]"
[[ $# -le 1 ]] || {
  echo "$usage" >&2
  exit 2
}
if [[ "$(uname -s)" != Darwin ]]; then
  echo "error: building the scratch app needs macOS with Xcode." >&2
  exit 2
fi

die() {
  echo "error: $*" >&2
  exit 1
}

repository=https://github.com/isaiah-harville/Pigeon
asset=PigeonClientSDKBindings.xcframework.zip
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
clone="$work/Pigeon"
dist="$work/dist"
export GIT_AUTHOR_NAME=scratch GIT_AUTHOR_EMAIL=scratch@pigeon.invalid
export GIT_COMMITTER_NAME=scratch GIT_COMMITTER_EMAIL=scratch@pigeon.invalid

if [[ $# -eq 0 ]]; then
  git diff --quiet HEAD -- Package.swift sdks crates ||
    die "Package.swift, sdks, or crates has uncommitted changes. Commit them, then package again."
  [[ -f "target/sdk-dist/$asset" ]] ||
    die "target/sdk-dist/$asset is missing. Run \`scripts/package-sdk.sh\` first."
  cp -R target/sdk-dist "$dist"
  git clone --quiet "$PWD" "$clone"
  version="$("$clone/.github/scripts/sdk-version.sh")"
  published=false
else
  version="$1"
  read -r draft release < <(gh release view "v$version" --repo "$repository" \
    --json isDraft,targetCommitish --jq '"\(.isDraft) \(.targetCommitish)"')
  published=true
  if [[ "$draft" == true ]]; then
    published=false
    [[ "$release" =~ ^[0-9a-f]{40}$ ]] ||
      die "the draft v$version targets $release, which can still move. Draft it again with the SDK release workflow."
  else
    release="v$version"
  fi
  echo "==> Checking that $release holds only what its parent on main builds"
  git clone --quiet "$repository" "$clone"
  [[ -z "$(git -C "$clone" tag --list "$version")" ]] ||
    die "the tag $version exists beside v$version. Swift Package Manager may pick it. Delete it."
  [[ "$published" == true || -z "$(git -C "$clone" tag --list "v$version")" ]] ||
    die "the tag v$version exists before the release. GitHub would publish that commit instead of the draft's. Find out who made the tag, and delete it."
  gh release download "v$version" --repo "$repository" --dir "$dist" --pattern "$asset*"
  release="$(git -C "$clone" rev-parse "$release^{commit}")"
  git -C "$clone" merge-base --is-ancestor "$release^" origin/main ||
    die "the parent of $release is not on main."
  git -C "$clone" archive "$release" sdks/swift/Sources/PigeonClientSDK/Generated |
    tar -x -C "$dist" --strip-components 4
  gh attestation verify "$dist/$asset" --repo "${repository#https://github.com/}" \
    --signer-workflow "${repository#https://github.com/}/.github/workflows/sdk.yml" \
    --source-ref refs/heads/main --source-digest "$(git -C "$clone" rev-parse "$release^")"
  git -C "$clone" checkout --quiet --detach "$release^"
  [[ "$("$clone/.github/scripts/sdk-version.sh")" == "$version" ]] ||
    die "the parent of $release does not have the SDK version $version."
fi

bash scripts/commit-sdk-release.sh "$clone" "$dist"
if [[ $# -eq 1 && "$(git -C "$clone" rev-parse 'HEAD^{tree}')" != "$(git -C "$clone" rev-parse "$release^{tree}")" ]]; then
  git -C "$clone" diff --stat HEAD "$release" >&2
  die "$release holds more than its parent, the bindings, and the checksum of the released zip. Don't publish it."
fi

export CFFIXED_USER_HOME="$work/home"
mkdir -p "$CFFIXED_USER_HOME"
if [[ "$published" == true ]]; then
  package_url="$repository"
else
  git -C "$clone" tag "v$version"
  package_url="file://$clone"
  downloads="$work/packages/artifacts"
  mkdir -p "$downloads"
  asset_url="$repository/releases/download/v$version/$asset"
  cp "$dist/$asset" "$downloads/${asset_url//[^A-Za-z0-9]/_}"
fi

cp -R scripts/sdk-app "$work/app"
sed -i '' -e "s|PACKAGE_URL|$package_url|" -e "s|PACKAGE_VERSION|$version|" \
  "$work/app/App.xcodeproj/project.pbxproj"

build_app() {
  local name="$1" destination="$2"
  shift 2
  echo "==> Building the scratch app for $name"
  xcodebuild build -quiet -project "$work/app/App.xcodeproj" -scheme App \
    -derivedDataPath "$work/derived/${name// /-}" \
    -clonedSourcePackagesDirPath "$work/checkouts" -packageCachePath "$work/packages" \
    -scmProvider system -packageAuthorizationProvider netrc -destination "$destination" "$@"
}

build_app "an iOS device" "generic/platform=iOS"
build_app "the iOS simulator" "generic/platform=iOS Simulator" ARCHS=arm64
build_app "macOS" "generic/platform=macOS" ARCHS=arm64
build_app "the iPhone app on a Mac" "platform=macOS,arch=arm64,variant=Designed for iPad" \
  "SUPPORTED_PLATFORMS=iphoneos iphonesimulator"

resolved="$(find "$work/app" -name Package.resolved)"
[[ "$(plutil -extract pins.0.state.version raw "$resolved")" == "$version" ]] ||
  die "Xcode resolved another version: $(<"$resolved")"
echo "==> PigeonClientSDK $version from $package_url builds in an app"
