#!/bin/sh
# Lints the format of every tracked Swift file. CI sets SWIFT_FORMAT to the
# formatter in its pinned Swift image. Elsewhere this uses Xcode's, or the one
# on PATH, and refuses a version that could disagree with CI's.
set -eu

cd "$(dirname "$0")/.."

if [ -z "${SWIFT_FORMAT:-}" ]; then
  SWIFT_FORMAT="$(xcrun --find swift-format 2>/dev/null || command -v swift-format || true)"
  if [ -z "$SWIFT_FORMAT" ]; then
    echo "error: swift-format is missing. Install Xcode or a Swift toolchain, then rerun." >&2
    exit 1
  fi
  pinned="$(sed -nE 's/.*swift:([0-9]+\.[0-9]+)[^ ]*@sha256.*/\1/p' .github/workflows/swift.yml)"
  local_version="$("$SWIFT_FORMAT" --version)"
  case "$local_version" in
    "$pinned" | "$pinned".*) ;;
    *)
      echo "error: $SWIFT_FORMAT is $local_version, but CI uses $pinned and may disagree. Select Xcode with Swift $pinned, or set SWIFT_FORMAT to that version." >&2
      exit 1
      ;;
  esac
fi

# shellcheck disable=SC2086 # SWIFT_FORMAT may hold a command with arguments.
git ls-files -z '*.swift' | xargs -0 $SWIFT_FORMAT lint --parallel --strict || {
  echo "error: fix the format of the files above. \`git ls-files -z '*.swift' | xargs -0 xcrun swift-format format --in-place\` fixes most of it." >&2
  exit 1
}
