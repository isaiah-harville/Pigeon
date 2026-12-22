#!/bin/sh

set -eu

repository_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

check() {
    package_dir="$repository_root/$1"
    module=$2
    product=$3
    if [ ! -d "$package_dir/$product.xcframework" ] || [ ! -f "$package_dir/Sources/$module/Generated/pigeon_ffi.swift" ]; then
        echo "Generated $module artifacts are absent; skipping integrity check."
        return 0
    fi
    (
        cd "$package_dir"
        shasum -a 256 -c "$product.sha256"
    )
}

check apps/ios/PigeonFFI PigeonFFI PigeonFFIBindings
check sdks/swift PigeonClientSDK PigeonClientSDKBindings
