# pigeon-ffi

`pigeon-ffi` holds the UniFFI bindings that Swift uses to reach three crates:

- [`pigeon-core`](../pigeon-core), Pigeon's MLS messaging core.
- [`pigeon-mesh`](../pigeon-mesh), the framing of relay items.
- [`pigeon-client`](../pigeon-client): the pure 1:1 routing rules in its `route`
  module and, with the `sdk` feature, the whole client.

This crate is the only one that links UniFFI, so the other crates have no
binding code.

The FFI is deliberately thin. Versioned commands, app events, and ciphertext
cross it as opaque bytes through the transactional `FfiClient`. MLS state and
invite inbox keys stay inside `pigeon-core`. Identity keys stay in the app's
Keychain, and the app signs with them through the `PlatformIdentity` callback.
Swift cannot create or advance an MLS group directly.

## Build the XCFramework

`build-xcframework.sh` builds the crate with its `sdk` feature and writes what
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
bash build-xcframework.sh
swift test --package-path ../../sdks/swift
```
