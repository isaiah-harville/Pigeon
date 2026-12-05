# pigeon-ffi

UniFFI bindings that expose [`pigeon-core`](../pigeon-core) (Pigeon's MLS
messaging core) and [`pigeon-mesh`](../pigeon-mesh) (the
transport/mesh layer) to Swift. This crate is the only place that links UniFFI,
so `pigeon-core` and `pigeon-mesh` themselves stay free of any bindings coupling.

The FFI surface is deliberately thin: versioned commands, app events, and
ciphertext cross as opaque bytes through the transactional `FfiClient`.
MLS state and invite inbox keys remain inside `pigeon-core`. Identity keys stay
in the app's Keychain and sign through the `PlatformIdentity` callback. Swift
cannot construct or advance MLS groups directly.

## Build artifact, not source

`build-xcframework.sh` produces two things the Swift side consumes:

- `../Pigeon/PigeonFFI/PigeonFFIBindings.xcframework` — the compiled Rust
  (arm64 iOS device + simulator + macOS slices).
- `../Pigeon/PigeonFFI/Sources/PigeonFFI/Generated/*.swift` — the generated
  UniFFI Swift bindings.

**Both are gitignored build artifacts** — regenerated from `src/lib.rs` rather
than version-controlled. So after cloning, or after changing `src/lib.rs`, run:

```sh
bash pigeon-ffi/build-xcframework.sh
```

CI regenerates them the same way before building the app or running the
`PigeonFFI` Swift tests, so a change to the FFI surface is always reflected —
there is no committed copy that can go stale.

## Build only arm64

Pigeon ships Apple-Silicon-only (a Mac-designed-for-iPad build; all iOS devices
are arm64), so the script builds arm64 slices only — no x86_64.

## Tests

```sh
cargo test                                  # Rust-side FFI seam round-trip
swift test --package-path ../Pigeon/PigeonFFI # same, through the generated Swift
```

## The messaging SDK product

The `sdk` feature adds `src/sdk/`: bindings for
[`pigeon-client`](../pigeon-client) (`MessagingClient`, its records, and
`MessagingError`), for apps that embed Pigeon without the Pigeon app. The
app's XCFramework is built without it. `build-xcframework.sh --sdk` builds the
second product into `../Pigeon/PigeonClientSDK/`; see that package's README
for the host contract.

```sh
cargo test --features sdk                         # the SDK seam, no relay
bash build-xcframework.sh --sdk
swift test --package-path ../Pigeon/PigeonClientSDK
```
