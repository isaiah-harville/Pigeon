#!/bin/sh
# Fails when Swift code outside the optional PigeonCloudHistory module reaches
# iCloud. Only history keys may sync (docs/design/multi-device-history.md), so one file may make a
# synchronizable Keychain item. The Pigeon app and PigeonClientSDK must not link
# CloudKit, and the app keeps its own history.
#
# Usage: scripts/check-swift-icloud.sh
set -eu

cd "$(dirname "$0")/.."

module='sdks/swift/Sources/PigeonCloudHistory/'
keys="${module}CloudHistoryKeys.swift"
failed=0

refuse() {
  if [ -n "$1" ]; then
    printf '%s\n' "$1" | sed 's/^/error: /' >&2
    echo "error: $2" >&2
    failed=1
  fi
}

sources=$(git ls-files --cached --others --exclude-standard -- 'apps/ios/*.swift' 'apps/ios/*.pbxproj' 'apps/ios/*.entitlements' \
  'sdks/swift/Sources/*.swift')

synced=$(printf '%s\n' "$sources" | grep -vxF "$keys" | xargs grep -nHi 'synchronizable' /dev/null \
  | grep -vE 'kSecAttrSynchronizable as String: false,?$' || true)
refuse "$synced" "only $keys may name a synchronizable Keychain item; write \`kSecAttrSynchronizable as String: false\` for any other"

cloud=$(printf '%s\n' "$sources" | grep -v "^$module" \
  | xargs grep -nHE 'CloudKit|PigeonCloudHistory|icloud-|\.useHistory|\.useSharedHistory' /dev/null \
  | grep -v '^sdks/swift/Sources/PigeonClientSDK/HistoryStore.swift:' || true)
refuse "$cloud" "only $module may use CloudKit, and the Pigeon app keeps its own history"

[ "$failed" = 0 ] || exit 1
echo "only history keys sync, and only PigeonCloudHistory uses CloudKit"
