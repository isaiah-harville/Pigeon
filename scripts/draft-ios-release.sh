#!/usr/bin/env bash
set -euo pipefail

die() {
  echo "error: $*" >&2
  exit 1
}

[[ $# -eq 1 ]] || {
  echo "usage: scripts/draft-ios-release.sh <full commit hash the app was built from>" >&2
  exit 2
}
cd "$(dirname "$0")/.."

commit="$1"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] ||
  die "'$commit' is not a full commit hash. Pass all 40 characters, because a branch can move. \`git rev-parse HEAD\` prints them in the checkout you built from."
git cat-file -e "$commit^{commit}" 2>/dev/null && [[ -n "$(git branch --remotes --contains "$commit")" ]] ||
  die "$commit is on no branch of origin. Push the branch you built from, then run \`git fetch\`."

version="$(git show "$commit:apps/ios/VERSION" | tr -d '[:space:]')"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
  die "apps/ios/VERSION must hold a version such as 2.6.2, found '$version' at $commit."
project="$(git show "$commit:apps/ios/Pigeon.xcodeproj/project.pbxproj")"
grep -qF "MARKETING_VERSION = $version;" <<<"$project" ||
  die "the Xcode project at $commit does not build version $version, which apps/ios/VERSION names."

tag="ios-v$version"
[[ -z "$(git ls-remote origin "refs/tags/$tag" "refs/tags/v$version")" ]] ||
  die "app $version is already tagged. Raise the app version."
if gh release view "$tag" --json url >/dev/null 2>&1; then
  die "$tag already has a release. If it is an abandoned draft, delete it, then run this again."
fi

repository="$(gh repo view --json url --jq .url)"
gh release create "$tag" --draft --target "$commit" --title "Pigeon iOS $version" --notes-file - <<NOTES
Write what changed for users here before you publish.

[Changelog]($repository/blob/$tag/CHANGELOG.md)
NOTES
echo "==> Drafted $tag at $commit"
