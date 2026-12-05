# Releases and versions

The iOS target deliberately omits `ITSAppUsesNonExemptEncryption`. Before each
App Store or TestFlight submission, complete App Store Connect's encryption
questionnaire for the actual build and distribution regions, then attach any
documentation Apple requests. The project does not assert an exemption in its
build settings. See [Apple's export compliance overview](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/).

The app and its notification service extension need the App Group
`group.com.isaiah-harville.Pigeon` and the shared Keychain group enabled on
both App IDs, and both targets must carry the same version and build number.

Pigeon versions each deployable component independently. Versions come from
component manifests and are changed in normal reviewed pull requests:

| Component | Version source |
| --- | --- |
| iOS app | `Pigeon/VERSION` and app `MARKETING_VERSION` |
| Website | `site/VERSION` |
| Relay | `pigeon-relay/Cargo.toml` |
| Messaging core | `pigeon-core/Cargo.toml` |
| Mesh library | `pigeon-mesh/Cargo.toml` |
| Terminal client | `pigeon-cli/Cargo.toml` |
| Client library | `pigeon-client/Cargo.toml` |
| Swift messaging SDK | `Pigeon/PigeonClientSDK/VERSION` |

All versions use semantic versioning. The release-version workflow
(`.github/workflows/release-versions.yml`) fails a pull request that changes
the code, packaging, or deployment files of the iOS app, the website,
`pigeon-core` (including `proto/`), `pigeon-mesh`, or `pigeon-relay` without
bumping that component's version. It does not check `pigeon-cli`,
`pigeon-client`, or `PigeonClientSDK`; bump those by hand under the policy
below. Documentation-only changes do not require a bump.

Merges to `main` publish the `latest` website and relay container images. The
relay image is pushed only after the end-to-end suite passes. When the website
or relay's declared version changes, that merge also publishes the immutable
`vX.Y.Z` image tag. Git tags do not trigger releases.

Release workflows do not upload custom source archives. GitHub may display its
automatic source-code zip and tar links for a Git tag, but Pigeon does not build,
store, or attach duplicate source distributions.

## Rust crates

`pigeon-mesh` is still being considered for an eventual crates.io publication.
CI verifies its package on every relevant change. Publication remains manual
until maintainers configure a crates.io trusted publisher and explicitly approve
the first release.

`pigeon-core` is also a useful public library, but it is not publishable yet:
its build consumes the canonical protobuf schema from the workspace-level
`proto/` directory, which a crates.io package cannot contain. `pigeon-ffi` is an
internal Apple build bridge rather than an independently released component;
Cargo requires its manifest version, but Pigeon does not tag or enforce that
version. `pigeon-cli` is installed from source with `cargo install --path
pigeon-cli`. It and `pigeon-client`, the library it is built on, depend on
`pigeon-core`, so neither can be published to crates.io either. Embedders
depend on `pigeon-client` from Git, pinned to a commit. `pigeon-relay` is
distributed as a container. Every workspace crate except `pigeon-mesh` sets
`publish = false`: `pigeon-core`, `pigeon-ffi`, `pigeon-client`, `pigeon-cli`,
`pigeon-relay`, and the test-only `pigeon-e2e`.

## Embedding SDK

The embedding SDK is two products with one policy: the `pigeon-client` crate
and the `PigeonClientSDK` Swift package. Each has its own version, in
`pigeon-client/Cargo.toml` and `Pigeon/PigeonClientSDK/VERSION`. The embedding
guide is [Embed Pigeon in your app](pigeon-client/index.md).

Both stay below 1.0 while the API settles:

- Bump the minor version (0.1.x to 0.2.0) for a breaking change to the public
  API. Breaking changes include a removed or renamed item, a changed
  signature, a new required argument, a new variant in a public enum that
  callers match on, such as `EventBody`, and a changed meaning of an event or
  error.
- Bump the patch version (0.1.1 to 0.1.2) for anything else that changes what
  ships: a fix, a new function, or a dependency update.
- Bump the minor version when the client stops speaking a relay protocol
  version, because the embedder must then upgrade its relays too.
- Bump `PigeonClientSDK` whenever the `pigeon-client` version it wraps changes,
  by at least the same kind of bump.

A release states the relay protocols the client speaks. Today these are relay
mailbox protocol 5, which also carries invite inboxes, group relay protocol 9,
and TLS with `X25519MLKEM768` only. The constants are
`pigeon_client::relay::wire::PROTOCOL_VERSION` and
`pigeon_client::group_relay::wire::PROTOCOL_VERSION`.

### Packaging the Swift SDK

The `SDK package` workflow (`.github/workflows/sdk.yml`) runs only when a
maintainer starts it. It runs the end-to-end suite, builds the SDK with
`pigeon-ffi/build-xcframework.sh --sdk`, and runs the Swift SDK suite against a
live relay. `--sdk` builds with the workspace's `sdk` Cargo profile (fat LTO,
optimized for size), so the zip holds the size-tuned libraries.
`scripts/measure-sdk-size.sh` measures what the SDK adds to an app. Then `scripts/package-sdk.sh` writes
`target/sdk-dist/`:

- `PigeonClientSDKBindings.xcframework.zip`, the release asset.
- `PigeonClientSDKBindings.xcframework.zip.sha256`, its SwiftPM checksum.
- `PigeonClientSDK/`, the Swift package that apps add. Its `Package.swift`
  downloads the zip from the GitHub release `sdk-v<version>` and checks the
  checksum.

The script builds a copy of that package against the local zip before it
finishes. The workflow uploads `target/sdk-dist/` as a workflow artifact. With
`attach` set, it also uploads the zip and the checksum to the release
`sdk-v<version>`. The release must already exist. The workflow never creates
a tag or a release, and it never replaces an asset that is already there.

To package locally on a Mac, run:

```sh
bash pigeon-ffi/build-xcframework.sh --sdk
scripts/package-sdk.sh
```

## iOS 2.0 release gates

2.0 is the post-quantum clean break. Before distributing it through TestFlight
or the App Store, close the device items in the release checklist of
[the post-quantum migration plan](design/post-quantum-migration-plan.md#release-checklist)
on two physical iPhones, and repeat the 1.4 gates below, which still apply:

- Scan a v4 QR code and verify the contact end to end.
- Verify locked-device delivery on all three paths: running app, cold relaunch
  while locked, and the notification extension spool.
- Measure ML-DSA-65 sign and verify time, one BLE hop for a 3.4 KB message, and
  the notification extension's memory peak while spooling a large commit.
- Exchange a message between the terminal client and the app over a relay.

## iOS 1.4 release gates

Before distributing the group-chat and device-move build, record a passing
reviewed CI run and complete these checks on two physical iPhones. Simulators
cannot establish the required BLE and Multipeer behavior or validate locked
background delivery.

- Create a group, join through public and private invites, send and receive
  across BLE and relay links, remove a member, rotate the group capability,
  and verify the removed member cannot send or receive.
- Lock a running recipient and verify messages are durably recorded. Relaunch
  the app cold while locked, then unlock and verify relay redelivery without a
  lost or duplicated message.
- Move an identity and live group state between unlocked phones. Confirm the
  comparison code on both screens, verify the old phone rotates identity, and
  verify the new phone retains group membership without saved message history.
- Interrupt the move before staging, after staging, during source retirement,
  and after source retirement but before destination activation. Reopen both
  phones and verify either a safe resume or an explicit recovery state.
- With the app not running and the phone locked, send several messages. Verify
  the push runs the notification service extension (the relay mailbox empties),
  then unlock and verify each message appears exactly once.
- Reinstall while a Keychain identity survives. Verify Pigeon requires an
  explicit fresh start and rotates the identity; it must not silently reuse a
  key with missing encrypted session state.

An independent security review of Pigeon's integration remains required before
claiming the app is audited or production-secure. See `SECURITY_MODEL.md`.
