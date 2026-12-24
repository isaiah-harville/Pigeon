# PigeonClientSDK

`PigeonClientSDK` is a Swift package that embeds Pigeon messaging in another
app. It gives the app 1:1 chats, groups, invite links, message requests,
blocking, relay changes, and contacts that the app's own account system vouches
for. It wraps [`pigeon-client`](../../crates/pigeon-client) through UniFFI, so the app
runs the same delivery code as the `pigeon` terminal client and the end-to-end
harness. It does not need the Pigeon app.

The package is [MPL-2.0](LICENSE), like the rest of the SDK path
([ADR 0007](../../docs/adr/0007-the-sdk-path-is-mpl-2-0.md)). A closed-source
app can link it. Changes to Pigeon's own files stay MPL-2.0.

## Add it to an app

In Xcode, choose **File > Add Package Dependencies**, enter
`https://github.com/isaiah-harville/Pigeon`, and pick a version from 3.0.0 on. The
[Swift quickstart](../../crates/pigeon-client/docs/swift.md#add-the-package) has the
details, and says what to do if 3.0.0 is not out yet. Pigeon has not had an independent security audit.

## Build

The XCFramework and the generated Swift bindings are build products, so they
are not committed. Build and test them with these commands:

```sh
bash crates/pigeon-ffi/build-xcframework.sh
swift test --package-path sdks/swift
```

The first command builds `pigeon-ffi` with its `sdk` and `history` features, as arm64 only,
for iOS devices, the iOS simulator, and macOS. It writes
`PigeonClientSDKBindings.xcframework` and `Sources/PigeonClientSDK/Generated/`.
The SDK builds with the workspace's `sdk` profile, which optimizes for size, and for speed in the messaging core and its cryptography.
It adds about 12 MB to an arm64 iOS app, as measured by
`scripts/measure-sdk-size.sh`. The release zip of the XCFramework is about
47 MB.

`swift test` runs the offline tests and skips the live ones. To run the live
tests against a real relay behind the post-quantum TLS proxy, run this command:

```sh
scripts/e2e.sh --swift
```

## Embedding guide

The guide in [crates/pigeon-client/docs](../../crates/pigeon-client/docs/index.md) covers the
Swift and Rust quickstarts, the event contract, trust levels, errors, and how
an app receives while iOS suspends it. It is published as
[Embed Pigeon in your app](https://docs.pigeonwire.app/pigeon-client/). The
Swift quickstart's code is `Tests/PigeonClientSDKTests/QuickstartTests.swift`,
which `scripts/e2e.sh --swift` runs against a live relay.

## History in iCloud

`PigeonCloudHistory`, a second library in this package, keeps message history in the
user's iCloud, sealed, so that a new device gets the old messages. It is optional. An
app that leaves it out links no CloudKit and needs no iCloud entitlement. It adds
about 0.1 MB. See
[Keep history in iCloud](../../crates/pigeon-client/docs/icloud-history.md).

## Receiving while suspended

`BackgroundDelivery` and `PigeonNotificationService` let an iOS app receive
while iOS suspends it. The app's own relay pushes, and the app's notification
service extension moves the mailbox into a spool in the app group's
container. It never opens the vault. The app applies the spool with
`receiveSpooled` before `start`. The extension needs a copy of the root seed
in a Keychain item shared with the app. The guide's
[background section](../../crates/pigeon-client/docs/swift.md#background-execution-on-ios)
lists the steps and what that copy exposes.

## Versions and packaging

The manifest is [`Package.swift`](../../Package.swift) at the root of the repository, so
that an app can add the package by the repository's URL. `Package.swift` here is a link to it.
The version is `pigeon-client`'s. [Releases and versions](../../docs/RELEASING.md#embedding-sdk)
says how a release is made.
