#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ $# -ne 1 || -z "${GITHUB_ACTIONS:-}" ]]; then
  echo "error: only the SDK release workflow drafts a release. Start it with \`gh workflow run sdk.yml --ref main -f draft=true\`." >&2
  exit 2
fi
dist="$1"
version="$(.github/scripts/sdk-version.sh)"
tag="v$version"
branch="release/$tag"

existing="$(git ls-remote origin "refs/tags/$tag" "refs/tags/$version" "refs/heads/$branch")"
if [[ -n "$existing" ]]; then
  echo "error: $tag, $version, or $branch already exists. If $tag is published, raise the SDK version on main. If it is an abandoned draft, delete the draft and $branch, then run this again." >&2
  exit 1
fi

bash scripts/commit-sdk-release.sh . "$dist"
git push origin "HEAD:refs/heads/$branch"
asset=PigeonClientSDKBindings.xcframework.zip
gh release create "$tag" "$dist/$asset" "$dist/$asset.sha256" \
  --draft --target "$(git rev-parse HEAD)" --title "Pigeon SDK $version" --notes-file - <<EOF
In Xcode, choose **File > Add Package Dependencies**, enter $GITHUB_SERVER_URL/$GITHUB_REPOSITORY, and pick $version.

- For iOS 26 and macOS 26 on Apple silicon. Pigeon has not had an independent security audit.
- Use relay 0.10.1 or newer, behind TLS that offers X25519MLKEM768. The [guide](https://docs.pigeonwire.app/pigeon-client/#what-it-speaks) lists what older relays lack.
- Built from $GITHUB_SHA by $GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID.
- SHA-256 of the zip: $(<"$dist/$asset.sha256")

[Changelog]($GITHUB_SERVER_URL/$GITHUB_REPOSITORY/blob/$tag/CHANGELOG.md)
EOF
