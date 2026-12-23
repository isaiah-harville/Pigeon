#!/usr/bin/env bash
set -euo pipefail

if [[ "${PIGEON_SKIP_FFI_BUILD:-0}" == "1" ]]; then
  echo "==> Skipping the XCFramework rebuild (using prebuilt artifacts)"
  exit 0
fi

CARGO_BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"
export PATH="$CARGO_BIN_DIR:/opt/homebrew/bin:/usr/local/bin:$PATH"

for tool in rustup cargo xcodebuild protoc protoc-gen-swift; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "error: Required build tool '$tool' was not found in PATH." >&2
    exit 1
  fi
done

cd "$(dirname "$0")"
CRATE_DIR="$(pwd)"
LIB_NAME="libpigeon_ffi.a"
BUILD_DIR="$CRATE_DIR/../../target"
APPLE_DEPLOYMENT_TARGET="26.0"
APPLE_BUILD_DIR="$BUILD_DIR/apple-$APPLE_DEPLOYMENT_TARGET-sdk"
PROFILE="sdk"
PRODUCT="PigeonClientSDKBindings"
PACKAGE_DIR="$CRATE_DIR/../../sdks/swift"
SWIFT_TARGET="PigeonClientSDK"
GEN_DIR="$(mktemp -d)"
trap 'rm -rf "$GEN_DIR"' EXIT

DEVICE_TARGET="aarch64-apple-ios"
SIM_TARGET="aarch64-apple-ios-sim"
MAC_TARGET="aarch64-apple-darwin"

echo "==> Ensuring Rust targets are installed"
rustup target add "$DEVICE_TARGET" "$SIM_TARGET" "$MAC_TARGET"

echo "==> Building $PROFILE static libs (symbols stripped via the release profile)"
for target in "$DEVICE_TARGET" "$SIM_TARGET" "$MAC_TARGET"; do
  if [[ "$target" == "$MAC_TARGET" ]]; then
    MACOSX_DEPLOYMENT_TARGET="$APPLE_DEPLOYMENT_TARGET" \
      CARGO_TARGET_DIR="$APPLE_BUILD_DIR" \
      cargo build --locked --profile "$PROFILE" --target "$target" --lib --features system-trust,history
  else
    IPHONEOS_DEPLOYMENT_TARGET="$APPLE_DEPLOYMENT_TARGET" \
      CARGO_TARGET_DIR="$APPLE_BUILD_DIR" \
      cargo build --locked --profile "$PROFILE" --target "$target" --lib --features system-trust,history
  fi
done

DEVICE_LIB="$APPLE_BUILD_DIR/$DEVICE_TARGET/$PROFILE/$LIB_NAME"
SIM_LIB="$APPLE_BUILD_DIR/$SIM_TARGET/$PROFILE/$LIB_NAME"
MAC_LIB="$APPLE_BUILD_DIR/$MAC_TARGET/$PROFILE/$LIB_NAME"

echo "==> Generating Swift bindings + C headers (matched generator)"
cargo run --locked \
  --config 'profile.dev.package."*".opt-level=0' \
  --config 'profile.dev.package.pigeon-core.opt-level=0' \
  --features bindgen --bin uniffi-bindgen -- generate \
  --library "$DEVICE_LIB" \
  --language swift \
  --out-dir "$GEN_DIR"

HEADERS_DIR="$GEN_DIR/headers"
mkdir -p "$HEADERS_DIR"
mv "$GEN_DIR"/*.h "$HEADERS_DIR/"
mv "$GEN_DIR"/*.modulemap "$HEADERS_DIR/module.modulemap"

echo "==> Assembling $PRODUCT.xcframework"
rm -rf "$PACKAGE_DIR/$PRODUCT.xcframework"
xcodebuild -create-xcframework \
  -library "$DEVICE_LIB" -headers "$HEADERS_DIR" \
  -library "$SIM_LIB" -headers "$HEADERS_DIR" \
  -library "$MAC_LIB" -headers "$HEADERS_DIR" \
  -output "$PACKAGE_DIR/$PRODUCT.xcframework"

echo "==> Refreshing generated Swift bindings in $SWIFT_TARGET"
GENERATED_SWIFT_DIR="$PACKAGE_DIR/Sources/$SWIFT_TARGET/Generated"
rm -rf "$GENERATED_SWIFT_DIR"
mkdir -p "$GENERATED_SWIFT_DIR"
cp "$GEN_DIR"/*.swift "$GENERATED_SWIFT_DIR/"

echo "==> Generating the app's Swift protobuf bindings"
PROTO_DIR="$CRATE_DIR/../pigeon-core/proto"
APP_GENERATED_DIR="$CRATE_DIR/../../apps/ios/PigeonFFI/Sources/PigeonFFI/Generated"
rm -rf "$APP_GENERATED_DIR"
mkdir -p "$APP_GENERATED_DIR"
protoc \
  --proto_path="$PROTO_DIR" \
  --swift_out="$APP_GENERATED_DIR" \
  "$PROTO_DIR/pigeon/wire/v1/attachment.proto" \
  "$PROTO_DIR/pigeon/wire/v1/identity.proto" \
  "$PROTO_DIR/pigeon/wire/v1/link_preview.proto" \
  "$PROTO_DIR/pigeon/wire/v1/person.proto" \
  "$PROTO_DIR/pigeon/wire/v1/pairwise.proto" \
  "$PROTO_DIR/pigeon/wire/v1/group.proto" \
  "$PROTO_DIR/pigeon/wire/v1/group_membership.proto" \
  "$PROTO_DIR/pigeon/wire/v1/message_change.proto" \
  "$PROTO_DIR/pigeon/wire/v1/client.proto" \
  "$PROTO_DIR/pigeon/wire/v1/checkpoint.proto"

echo "==> Writing $PRODUCT.sha256"
MANIFEST="$PACKAGE_DIR/$PRODUCT.sha256"
(
  cd "$PACKAGE_DIR"
  find "$PRODUCT.xcframework" "Sources/$SWIFT_TARGET/Generated" -type f ! -name '*.a' ! -name Info.plist ! -name .DS_Store |
    LC_ALL=C sort |
    while IFS= read -r file; do shasum -a 256 "$file"; done
) >"$MANIFEST.tmp"
mv "$MANIFEST.tmp" "$MANIFEST"

echo "==> Done: $PACKAGE_DIR/$PRODUCT.xcframework"
