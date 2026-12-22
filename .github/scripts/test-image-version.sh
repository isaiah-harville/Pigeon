#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p "$fixture/.github/scripts" "$fixture/pigeon-relay/src" "$fixture/bin"
cp "$repo_root/.github/scripts/"{image-version.sh,check-version-bumps.sh,repository-layout.sed} "$fixture/.github/scripts/"

cat > "$fixture/bin/docker" <<'DOCKER'
#!/usr/bin/env bash
if [[ -n "${REGISTRY_ERROR:-}" ]]; then
  echo "ERROR: $REGISTRY_ERROR" >&2
  exit 1
elif [[ -n "${PUBLISHED_REVISION:-}" ]]; then
  printf '{"linux/amd64":{"config":{"Labels":{"org.opencontainers.image.revision":"%s"}}}}\n' \
    "$PUBLISHED_REVISION"
else
  echo "ERROR: $4: not found" >&2
  exit 1
fi
DOCKER
chmod +x "$fixture/bin/docker"
export PATH="$fixture/bin:$PATH"

commit() {
  git -C "$fixture" add .
  git -C "$fixture" -c user.email=release-test@pigeon.invalid -c user.name="Pigeon release test" \
    commit -qm "$1"
}

resolve() {
  bash "$fixture/.github/scripts/image-version.sh" \
    pigeon-relay "$relay/Cargo.toml" registry.invalid/relay 2>&1
}

expect_output() {
  local name="$1" expected="$2" output
  output="$(resolve)" || { echo "error: $name failed: $output" >&2; exit 1; }
  grep -qx "$expected" <<< "$output" || { echo "error: $name printed: $output" >&2; exit 1; }
}

expect_failure() {
  local name="$1" expected="$2" output
  if output="$(resolve)"; then
    echo "error: $name passed: $output" >&2
    exit 1
  fi
  grep -qF "$expected" <<< "$output" || { echo "error: $name printed: $output" >&2; exit 1; }
}

relay=pigeon-relay
git -C "$fixture" init -q
printf '[package]\nversion = "0.2.0"\n' > "$fixture/$relay/Cargo.toml"
printf 'first\n' > "$fixture/$relay/src/main.rs"
commit "first pull request bumps to 0.2.0"
first="$(git -C "$fixture" rev-parse HEAD)"

expect_output "a version the registry lacks" "publish_version=true"
PUBLISHED_REVISION="$first" expect_output "an unchanged relay" "publish_version=false"

printf 'notes\n' > "$fixture/README.md"
commit "docs only"
PUBLISHED_REVISION="$first" expect_output "a docs-only change" "publish_version=false"

mkdir "$fixture/crates"
git -C "$fixture" mv pigeon-relay crates/
relay=crates/pigeon-relay
commit "move the relay"
PUBLISHED_REVISION="$first" expect_output "a relay that only moved" "publish_version=false"

printf 'second\n' > "$fixture/$relay/src/main.rs"
commit "second pull request also bumps to 0.2.0"
PUBLISHED_REVISION="$first" expect_failure "a second change under a published version" \
  "Bump the version in crates/pigeon-relay/Cargo.toml"

REGISTRY_ERROR="403 Forbidden" expect_failure "a registry error" "could not look up"
