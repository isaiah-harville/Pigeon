# pigeon-ffi

`pigeon-ffi` holds the UniFFI bindings that Swift and Python use to reach two crates:

- [`pigeon-core`](../pigeon-core), Pigeon's MLS messaging core.
- [`pigeon-client`](../pigeon-client), with the `sdk` feature: the whole client.
  Without it, one rule from its `route` module. The `history` feature adds the
  message history that the client can keep.

This crate is the only one that links UniFFI, so the other crates have no
binding code.

A host sends and receives through `MessagingClient`. `FfiClient` runs the core
alone, as versions of the Pigeon app before 2.6.0 did, and exists so an update can
hand over what that core still holds. MLS state stays inside `pigeon-core`.
Identity keys can stay in the host's Keychain, and the host signs with them
through the `PlatformIdentity` callback.

## Build the XCFramework

`build-xcframework.sh` builds the crate with its `sdk` and `history` features and writes what
the Swift packages use:

- `../../sdks/swift/PigeonClientSDKBindings.xcframework`, the compiled Rust, with
  arm64 slices for iOS devices, the iOS simulator, and macOS. The Pigeon app and
  every app that embeds the SDK link it.
- `../../sdks/swift/Sources/PigeonClientSDK/Generated/*.swift`, the generated
  UniFFI Swift bindings.
- `../../apps/ios/PigeonFFI/Sources/PigeonFFI/Generated/*.swift`, the generated
  protobuf types that only the app uses.

All are build products. Git ignores them, so build them after you clone the
repository and after you change the FFI in `src/`:

```sh
bash crates/pigeon-ffi/build-xcframework.sh
```

CI builds them the same way before it builds the app or runs the Swift tests. There is no committed copy to go stale.

## Generate bindings

The `uniffi-bindgen` binary in this crate needs the `bindgen` feature, which
keeps UniFFI's generator out of the library and so out of the XCFramework.
Point it at a library built from this crate, such as
`target/release/libpigeon_ffi.dylib`:

```sh
cargo run --features bindgen --bin uniffi-bindgen -- generate \
  --library <library> --language <swift or python> --out-dir <dir>
```

## Build only arm64

Every iOS device is arm64, and the app runs on a Mac only as an iPad app on
Apple silicon. So the script builds arm64 slices only, with no x86_64.

## Tests

```sh
cargo test                                    # the FFI seam, from Rust
swift test --package-path ../../apps/ios/PigeonFFI # the same seam, through the generated Swift
```

## The messaging SDK

The `sdk` feature adds `src/sdk/`, the bindings for
[`pigeon-client`](../pigeon-client): `MessagingClient`, its records, and
`MessagingError`. Other apps use them to embed Pigeon without the Pigeon app.
The README of the Swift package in `../../sdks/swift/` links to the host contract.

```sh
cargo test --features sdk                         # the SDK seam, with no relay
cargo test --features history                     # and message history
bash build-xcframework.sh
swift test --package-path ../../sdks/swift
```
