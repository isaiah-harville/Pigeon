#!/usr/bin/env bash
#
# Measures how much the app's bridge (PigeonFFIBindings) and the embeddable
# SDK (PigeonClientSDKBindings) add to a linked iOS app, as an App Store
# device install would see it.
#
# For each product it builds the aarch64-apple-ios static lib the way
# build-xcframework.sh does (the app bridge with the `release` profile, the
# SDK with the `sdk` profile, in the same target directories), links it into an empty
# arm64 iOS executable with dead stripping, keeps every exported UniFFI
# function of that product's surface alive (an integrator that calls the
# whole API), strips the result as an Xcode release archive does, and
# subtracts the same executable linked without the library. It also compiles
# the product's Swift layer (the generated UniFFI bindings, plus the SDK's own
# Swift sources) with -O and whole-module optimization and reports its object
# size, an upper bound on what the Swift layer adds.
#
# Pigeon is arm64-only, so app thinning leaves one slice and the device
# install size of the code is the stripped arm64 executable.
#
# The SDK surface is the UniFFI functions the `sdk` feature adds. The SDK lib
# also carries the app bridge's functions; an SDK host does not call them,
# so dead stripping removes them.
#
# Usage: scripts/measure-sdk-size.sh
# Experiments: PIGEON_SDK_PROFILE=release builds the SDK like the app bridge.
# To try other settings, set CARGO_PROFILE_<NAME>_* (for example
# CARGO_PROFILE_RELEASE_LTO=fat) with PIGEON_SIZE_TARGET_SUFFIX=-lto so the
# objects land in their own target directory.
set -euo pipefail

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
DEPLOYMENT_TARGET="26.0"
TRIPLE="arm64-apple-ios$DEPLOYMENT_TARGET"
SDKROOT="$(xcrun --sdk iphoneos --show-sdk-path)"
SUFFIX="${PIGEON_SIZE_TARGET_SUFFIX:-}"
SDK_PROFILE="${PIGEON_SDK_PROFILE:-sdk}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

build_lib() {
  local dir="$1" profile="$2"
  shift 2
  IPHONEOS_DEPLOYMENT_TARGET="$DEPLOYMENT_TARGET" CARGO_TARGET_DIR="$dir" \
    cargo build --locked --profile "$profile" --target aarch64-apple-ios -p pigeon-ffi --lib "$@" >&2
}

APP_DIR="$ROOT/target/apple-$DEPLOYMENT_TARGET$SUFFIX"
SDK_DIR="$ROOT/target/apple-$DEPLOYMENT_TARGET-sdk$SUFFIX"
echo "==> Building aarch64-apple-ios static libs" >&2
build_lib "$APP_DIR" release
build_lib "$SDK_DIR" "$SDK_PROFILE" --features sdk
APP_LIB="$APP_DIR/aarch64-apple-ios/release/libpigeon_ffi.a"
SDK_LIB="$SDK_DIR/aarch64-apple-ios/$SDK_PROFILE/libpigeon_ffi.a"

defined_globals() {
  # Xcode's nm cannot read the bitcode Rust embeds in its objects, so it
  # reads only the machine code and exits non-zero for the bitcode it skips.
  { nm -gU --no-llvm-bc "$1" 2>/dev/null || true; } | awk '{print $3}' | LC_ALL=C sort -u
}
defined_globals "$APP_LIB" | grep -E '^_(uniffi|ffi)_pigeon_ffi_' >"$WORK/app.syms"
defined_globals "$SDK_LIB" | grep -E '^_(uniffi|ffi)_pigeon_ffi_' >"$WORK/sdk-all.syms"
# The runtime half (RustBuffer, futures, checksums) plus the functions only
# the sdk feature adds.
grep -E '^_ffi_pigeon_ffi_' "$WORK/sdk-all.syms" >"$WORK/sdk.syms"
LC_ALL=C comm -13 "$WORK/app.syms" "$WORK/sdk-all.syms" | grep -E '^_uniffi_' >>"$WORK/sdk.syms"

printf 'int main(void) { return 0; }\n' >"$WORK/main.c"
xcrun clang -target "$TRIPLE" -isysroot "$SDKROOT" -O2 -c "$WORK/main.c" -o "$WORK/main.o"

link() {
  local out="$1" lib="$2" syms="$3"
  local args=()
  if [[ -n "$lib" ]]; then
    while IFS= read -r sym; do args+=("-Wl,-u,$sym"); done <"$syms"
    args+=("$lib" -framework Security -framework CoreFoundation -lc++ -liconv)
  fi
  xcrun clang -target "$TRIPLE" -isysroot "$SDKROOT" -Wl,-dead_strip "$WORK/main.o" \
    ${args[@]+"${args[@]}"} -o "$out"
  xcrun strip "$out"
}

link "$WORK/empty" "" ""
link "$WORK/app" "$APP_LIB" "$WORK/app.syms"
link "$WORK/sdk" "$SDK_LIB" "$WORK/sdk.syms"
link "$WORK/sdk-all" "$SDK_LIB" "$WORK/sdk-all.syms"

swift_layer() {
  local lib="$1" out="$2"
  shift 2
  local gen="$WORK/gen-$out"
  mkdir -p "$gen/headers"
  cargo run --locked --quiet --features bindgen --bin uniffi-bindgen -- generate \
    --library "$lib" --language swift --out-dir "$gen" >&2
  mv "$gen"/*.h "$gen/headers/"
  mv "$gen"/*.modulemap "$gen/headers/module.modulemap"
  xcrun swiftc -target "$TRIPLE" -sdk "$SDKROOT" -O -wmo -parse-as-library \
    -module-name "Measure$out" -I "$gen/headers" \
    -emit-object -o "$WORK/$out-swift.o" "$gen"/*.swift "$@"
}
swift_layer "$APP_LIB" app
swift_layer "$SDK_LIB" sdk "$ROOT"/Pigeon/PigeonClientSDK/Sources/PigeonClientSDK/*.swift

bytes() { stat -f %z "$1"; }
segments() {
  xcrun size -m "$1" | awk '/^Segment __TEXT:/{t=$3} /^Segment __DATA_CONST:/{c=$3} /^Segment __DATA:/{d=$3} END{printf "%s %s %s", t, c, d}'
}
object_size() { xcrun size "$1" | awk 'NR==2{print $1+$2+$3}'; }

EMPTY="$(bytes "$WORK/empty")"
report() {
  local name="$1" exe="$2" swift_obj="$3"
  local size added swift
  size="$(bytes "$exe")"
  added=$((size - EMPTY))
  read -r text const data <<<"$(segments "$exe")"
  swift="$(if [[ -n "$swift_obj" ]]; then object_size "$swift_obj"; else echo 0; fi)"
  printf '%-34s %12d %12d %12d %12d %12d %12d\n' "$name" "$size" "$added" "$text" "$const" "$data" "$swift"
}

echo
echo "UniFFI symbols kept: app bridge $(wc -l <"$WORK/app.syms"), SDK $(wc -l <"$WORK/sdk.syms"), SDK lib $(wc -l <"$WORK/sdk-all.syms")"
echo "Stripped arm64 iOS executables, bytes (empty host: $EMPTY; SDK profile: $SDK_PROFILE)"
printf '%-34s %12s %12s %12s %12s %12s %12s\n' product executable added __TEXT __DATA_CONST __DATA swift-layer
report "PigeonFFIBindings (app surface)" "$WORK/app" "$WORK/app-swift.o"
report "PigeonClientSDKBindings (SDK)" "$WORK/sdk" "$WORK/sdk-swift.o"
report "SDK lib, every function kept" "$WORK/sdk-all" ""
APP_ADDED=$(($(bytes "$WORK/app") - EMPTY + $(object_size "$WORK/app-swift.o")))
SDK_ADDED=$(($(bytes "$WORK/sdk") - EMPTY + $(object_size "$WORK/sdk-swift.o")))
echo
echo "Added with the Swift layer: app bridge $APP_ADDED, SDK $SDK_ADDED"
awk -v a="$APP_ADDED" -v s="$SDK_ADDED" \
  'BEGIN { printf "SDK against the app bridge: %+.1f%% (plan bound: +25%%)\n", (s / a - 1) * 100 }'
