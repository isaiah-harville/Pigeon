# PigeonClientSDK

A Swift package that embeds Pigeon messaging in another app: 1:1 chats, groups,
invite links, message requests and blocking, relay changes, and contacts
vouched for by the host's own account system. It wraps
[`pigeon-client`](../../pigeon-client) through UniFFI, so the host gets the
same delivery code as the `pigeon` terminal client and the end-to-end harness.
It does not need the Pigeon app.

License: [MPL-2.0](LICENSE), like the rest of the SDK path
([ADR 0007](../../docs/adr/0007-the-sdk-path-is-mpl-2-0.md)). A closed app can
link it; changes to Pigeon's own files stay MPL-2.0.

## Build

The XCFramework and the generated Swift bindings are build products, not
committed:

```sh
bash pigeon-ffi/build-xcframework.sh --sdk
swift test --package-path Pigeon/PigeonClientSDK
```

The first command builds `pigeon-ffi` with its `sdk` feature for iOS devices,
the iOS simulator, and macOS (arm64 only), and writes
`PigeonClientSDKBindings.xcframework` and `Sources/PigeonClientSDK/Generated/`.
The SDK builds with the workspace's `sdk` profile (fat LTO, size-optimized),
so it adds about 6.8 MB to an arm64 iOS app; `scripts/measure-sdk-size.sh`
measures it. `swift test` runs the offline tests and skips the live ones. To
run the live tests against a real relay behind the post-quantum TLS proxy:

```sh
scripts/e2e.sh --swift
```

## Embedding guide

The guide covers the Swift and Rust quickstarts, the event contract, trust
levels, errors, and the limits of background execution on iOS:
[pigeon-client/docs](../../pigeon-client/docs/index.md), published as
[Embed Pigeon in your app](https://docs.pigeonwire.app/pigeon-client/). The
Swift quickstart's code is `Tests/PigeonClientSDKTests/QuickstartTests.swift`,
which `scripts/e2e.sh --swift` runs against a live relay.

## Versions and packaging

The package's version is in [`VERSION`](VERSION). `scripts/package-sdk.sh`
builds the release zip, its checksum, and the distributable package. See
[Releases and versions](../../docs/RELEASING.md#embedding-sdk).
