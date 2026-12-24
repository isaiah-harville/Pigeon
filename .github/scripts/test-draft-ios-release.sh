#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
clone="$scratch/clone"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@pigeon.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@pigeon.invalid

mkdir "$scratch/bin"
cat >"$scratch/bin/gh" <<'GH'
#!/usr/bin/env bash
case "$1 $2" in
"release view") [[ -n "${EXISTING_RELEASE:-}" ]] ;;
"repo view") echo https://github.invalid/pigeon ;;
"release create") echo "gh $*" ;;
*) exit 9 ;;
esac
GH
chmod +x "$scratch/bin/gh"
export PATH="$scratch/bin:$PATH"

git init -q --bare "$scratch/origin.git"
git clone -q "$scratch/origin.git" "$clone" 2>/dev/null
mkdir -p "$clone/scripts" "$clone/apps/ios/Pigeon.xcodeproj"
cp "$repo_root/scripts/draft-ios-release.sh" "$clone/scripts/"

commit_version() {
  printf '%s\n' "$1" >"$clone/apps/ios/VERSION"
  printf 'MARKETING_VERSION = %s;\n' "$2" >"$clone/apps/ios/Pigeon.xcodeproj/project.pbxproj"
  git -C "$clone" add .
  git -C "$clone" commit -qm "app $1"
  git -C "$clone" rev-parse HEAD
}

expect() {
  local name="$1" status="$2" expected="$3" output actual=0
  shift 3
  output="$(bash "$clone/scripts/draft-ios-release.sh" "$@" 2>&1)" || actual=1
  if [[ "$actual" != "$status" ]] || ! grep -qF -- "$expected" <<<"$output"; then
    echo "error: $name exited $actual and printed: $output" >&2
    exit 1
  fi
}

built="$(commit_version 2.6.2 2.6.2)"
expect "a commit that is not pushed" 1 "is on no branch of origin" "$built"
git -C "$clone" push -q origin "HEAD:refs/heads/fix/app-2.6"
later="$(commit_version 2.7.0 2.7.0)"
mismatched="$(commit_version 2.8.0 2.7.0)"
git -C "$clone" push -q origin "HEAD:refs/heads/main"

expect "a build from a release branch" 0 "gh release create ios-v2.6.2 --draft --target $built" "$built"
expect "a branch name" 1 "is not a full commit hash" main
expect "a short hash" 1 "is not a full commit hash" "${built:0:8}"
expect "an Xcode project with another version" 1 "does not build version 2.8.0" "$mismatched"
EXISTING_RELEASE=1 expect "a version that has a draft" 1 "already has a release" "$built"
git -C "$clone" push -q origin "$built:refs/tags/ios-v2.6.2" "$later:refs/tags/v2.7.0"
expect "a released version" 1 "app 2.6.2 is already tagged" "$built"
expect "a version released under an old tag" 1 "app 2.7.0 is already tagged" "$later"

echo "App releases are drafted as ios-v tags, from a pushed commit, once per version."
