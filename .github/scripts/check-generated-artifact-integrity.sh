#!/bin/sh

set -eu

repository_root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

check() {
    package_dir="$repository_root/Pigeon/$1"
    product=$2
    if [ ! -d "$package_dir/$product.xcframework" ] || [ ! -f "$package_dir/Sources/$1/Generated/pigeon_ffi.swift" ]; then
        echo "Generated $1 artifacts are absent; skipping integrity check."
        return 0
    fi
    (
        cd "$package_dir"
        shasum -a 256 -c "$product.sha256"
    )
}

check PigeonFFI PigeonFFIBindings
check PigeonClientSDK PigeonClientSDKBindings
