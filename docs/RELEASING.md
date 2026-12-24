# Releases and versions

The iOS target leaves out `ITSAppUsesNonExemptEncryption` on purpose, so the
project does not claim an exemption in its build settings. Before each App
Store or TestFlight submission, complete App Store Connect's encryption
questionnaire for that build and its distribution regions. Then attach any
documentation Apple asks for. See
[Apple's export compliance overview](https://developer.apple.com/help/app-store-connect/manage-app-information/overview-of-export-compliance/).

The app and its notification service extension need the App Group
`group.com.isaiah-harville.Pigeon` and the shared Keychain group enabled on
both App IDs. Both targets must carry the same version and build number.

Pigeon versions each deployable component on its own. Each version lives in the
component's manifest, and you change it in an ordinary reviewed pull request.

| Component | Version source |
| --- | --- |
| iOS app | `apps/ios/VERSION` and app `MARKETING_VERSION` |
| Website | `site/VERSION` |
| Relay | `crates/pigeon-relay/Cargo.toml` |
| Messaging core | `crates/pigeon-core/Cargo.toml` |
| Relay item framing | `crates/pigeon-mesh/Cargo.toml` |
| Terminal client | `crates/pigeon-cli/Cargo.toml` |
| Embedding SDK: Rust, Swift, and Python | `crates/pigeon-client/Cargo.toml` and `sdks/python/pyproject.toml`, always equal |

All versions use semantic versioning. The release-version workflow
(`.github/workflows/release-versions.yml`) fails a pull request that changes
the code, packaging, or deployment files of one of these components without
bumping its version:

- the iOS app, including its extensions, `apps/ios/Shared`, `apps/ios/PigeonFFI`,
  and the parts of `pigeon-ffi` it calls (all but `crates/pigeon-ffi/src/sdk`)
- the website
- `pigeon-core`, including its wire schemas in `crates/pigeon-core/proto/`
- `pigeon-mesh`
- `pigeon-relay`
- `pigeon-cli`
- the embedding SDK, including the `pigeon-client` and `pigeon-ffi` code it wraps,
  if the version on `main` is already released

It checks that the version changed, not by how much; the policy below says
which part to bump. A change to documentation only needs no bump.

Every merge to `main` publishes the `latest` website and relay container
images. The relay image is pushed only after the end-to-end suite passes. When
a merge changes the website's or the relay's declared version, it also
publishes the immutable `vX.Y.Z` image tag. Git tags do not trigger releases.

GitHub releases and Git tags are for two components only:

| Release | Git tag | Drafted by |
| --- | --- | --- |
| Embedding SDK | `v<version>`, from 3.0.0 on | the [`SDK release`](#release-the-swift-sdk) workflow |
| iOS app | `ios-v<version>` | the [`iOS app release`](#release-the-ios-app) workflow |

Both workflows only make a draft. A maintainer publishes it, and that creates the tag.

A published image tag is never replaced. If two pull requests bump to the same
version, the second one's image job can find the tag already published from the
first. It then fails without pushing any image. Bump the version again in a new
pull request. The job compares the same files as the version check, so a merge
that changes only `Cargo.lock` still updates `latest` alone.

Release workflows upload no source archives of their own. GitHub may show its
automatic source-code zip and tar links for a Git tag, but Pigeon does not
build, store, or attach a second copy of the source.

## Rust crates

`pigeon-mesh`, `pigeon-core`, and `pigeon-client` are the crates an embedder
adds from crates.io. CI packages all three on every relevant change, in
dependency order, without publishing:

```sh
cargo package -p pigeon-mesh -p pigeon-core -p pigeon-client --locked
```

`pigeon-core` keeps its protobuf wire schemas in `crates/pigeon-core/proto/`, inside
the crate, so its package carries them. None of the three is published yet.
Publication stays manual until maintainers configure a crates.io trusted
publisher and approve the first release. Until then, embedders depend on
`pigeon-client` from Git, pinned to a commit. `pigeon-mesh` and `pigeon-core` keep
versions of their own.

`pigeon-ffi` is an internal bridge for the Apple build, not a component with
its own releases. Cargo requires a version in its manifest, but Pigeon does not
tag or check that version. You install `pigeon-cli` from source with
`cargo install --path pigeon-cli`. `pigeon-relay` ships as a container image.
`pigeon-ffi`, `pigeon-cli`, `pigeon-relay`, and the test-only `pigeon-e2e` set
`publish = false`.

## Embedding SDK

The embedding SDK is three products: the `pigeon-client` crate, the
`PigeonClientSDK` Swift package, and the `pigeonwire` Python package. They share
one version and one Git tag, `v<version>`. The embedding guide is
[Embed Pigeon in your app](pigeon-client/index.md).

Swift Package Manager reads every tag of the form `1.2.3` or `v1.2.3` in the
repository as a version of the package. The app used `v1.0.0` to `v2.4.0`, so the SDK
starts at 3.0.0. **Tag an app release `ios-v<version>`**, which Swift Package Manager
ignores. The app keeps its own version, because an app update and a breaking API change
are different things. The [`iOS app release`](#release-the-ios-app) workflow makes that tag for
you. `scripts/check.sh` fails when the SDK versions differ, or are not
above 2.4.0. Use plain numbers only: SemVer and PyPI write a beta differently.

Raise the version once per release, by the largest change since the last one:

- The major version for a breaking change to the public API. Breaking changes
  include a removed or renamed item, a changed signature, a new required
  argument, a new variant in a public enum that callers match on (such as
  `EventBody`), and a changed meaning of an event or error. Also raise it when
  the client stops speaking a relay protocol version, because the embedder must
  then upgrade its relays too.
- The minor version for a new function or another compatible addition.
- The patch version for a fix or a dependency update.

Set the version in both files, then run `cargo metadata --format-version 1` and
`uv lock --directory sdks/python` to update the lockfiles.

Each release states the relay protocols that the client speaks. Today the
client speaks relay mailbox protocols 5 and 6, which also carry invite
inboxes, group relay protocols 9 and 10, and blob protocol 1, and uses quiet
and live delivery only where the relay chose 6 or 10. Its relay TLS offers only
`X25519MLKEM768`. The protocol ranges are `MIN_PROTOCOL_VERSION` to
`PROTOCOL_VERSION` in `pigeon_client::relay::wire` and
`pigeon_client::group_relay::wire`, and blob protocol 1 is
`pigeon_client::attachment::wire::PROTOCOL_VERSION`.

### Release the Swift SDK

`Package.swift` at the root is the package's only manifest, and
`sdks/swift/Package.swift` is a link to it. On `main` it uses the XCFramework that
`crates/pigeon-ffi/build-xcframework.sh` builds in `sdks/swift/`. A release needs three
things that `main` does not hold: the generated Swift bindings, the zip's URL, and its
checksum. They go into one commit on top of `main`, and only that commit gets the tag.
[Element's Matrix SDK](https://github.com/matrix-org/matrix-rust-components-swift) and
[Automerge](https://github.com/automerge/automerge-swift/blob/main/notes/release-process.md)
release the same way: build once, commit the checksum of that zip, then tag.

You need write access to the repository, and a Mac with Xcode for step 3.

1. On `main`, check that the SDK version is the one to release and that
   [CHANGELOG.md](https://github.com/isaiah-harville/Pigeon/blob/main/CHANGELOG.md)
   describes it.
   Check that both [repository settings](#release-settings) are on.
2. Start the `SDK release` workflow, and wait until it passes:

   ```sh
   gh workflow run sdk.yml --ref main -f draft=true
   ```

   Until it finishes, merge nothing that changes `.github/workflows/`. GitHub would refuse the
   release branch, because a workflow may not push workflow files that differ from `main`.
   If that happens, start the workflow again.

3. Check the draft on your Mac, with the version in place of `3.0.0`:

   ```sh
   scripts/test-sdk-package.sh 3.0.0
   ```

4. Read the draft on GitHub, then publish it. Do it right after step 3. GitHub creates the tag `v3.0.0` when
   you do. This step can't be undone: the version can never be used again.

   ```sh
   gh release edit v3.0.0 --draft=false
   ```

5. Run `scripts/test-sdk-package.sh 3.0.0` again. It now downloads the package from
   GitHub, as an app does.
6. Delete the branch `release/v3.0.0`. The tag keeps the commit.

The workflow (`.github/workflows/sdk.yml`) runs the end-to-end suite, builds the SDK
without a cache, runs the Swift suite against a live relay, zips the XCFramework, and
builds an app with the package. Its last job, `draft`, is the only one that can write to
the repository. It attests the zip, pushes the release commit to `release/v<version>` and attaches the
zip and its checksum to a draft release. It refuses a version whose tag or branch exists,
and it never publishes. Without `draft`, the workflow only builds and tests. No pull request
starts it.

`scripts/test-sdk-package.sh` with a version checks two things before it builds an app.
It makes the release commit again from its parent on `main` and the attached zip, and fails if
the two differ. So the tag can hold nothing but reviewed code, the bindings that
`sdks/swift/PigeonClientSDKBindings.sha256` names on `main`, and the checksum. It also checks
the [attestation](https://docs.github.com/en/actions/concepts/security/artifact-attestations)
that this workflow built the zip from that parent. You can't check the compiled code by
building it again: the libraries contain the build machine's paths, and zipping the same files
twice gives two checksums.

#### Release settings

Two repository settings protect what apps download:

- [Immutable releases](https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases)
  are on. Nobody can move the tag or replace the zip after step 4. Keep them on.
- Swift Package Manager reads tags, not releases, and it also takes a tag without the `v`. So
  anyone who can push such a tag can publish a version without a release. That is why
  the tag ruleset `Version tags` under **Settings > Rules** covers `v*` and `[0-9]*`. Only
  repository admins may create, update, or delete such a tag. Keep it on.

To try the packaging without GitHub, commit your work and run:

```sh
bash crates/pigeon-ffi/build-xcframework.sh
scripts/package-sdk.sh
scripts/test-sdk-package.sh
```

The last command commits and tags in a scratch clone, never in your checkout. Swift Package
Manager downloads only over HTTPS, so the script puts the zip in a scratch download
cache under its release URL. Swift Package Manager still checks the checksum.
`scripts/measure-sdk-size.sh` measures how much the SDK adds to an app.

### Building the Python SDK

The `Python SDK` workflow (`.github/workflows/python.yml`) builds a wheel for
macOS arm64 and for Linux x86_64 and arm64 (manylinux 2.28), and runs the
package's tests against a live relay with each wheel
(`scripts/e2e.sh --python`). A pull request builds only the Linux x86_64 wheel; a
maintainer starts the workflow to get all three. It uploads the wheels as workflow artifacts and
publishes nothing to PyPI.

To build and test the wheel locally, run:

```sh
scripts/e2e.sh --python
```

The wheel lands in `target/python-wheels/`.

## Release the iOS app

1. Build and test the app from a commit on `main` or on a release branch, and push that
   branch. Finish the release gates below.
2. Start the workflow with the full hash of the commit you built:

   ```sh
   gh workflow run ios-release.yml --ref main -f commit=<commit>
   ```

   It reads the version from that commit and drafts the release `ios-v<version>`. It
   refuses a version that has a tag, and a commit whose Xcode project has another
   version. It does not build the app or send it to Apple.
3. Write the release notes in the draft, then publish it when the build is out:

   ```sh
   gh release edit ios-v<version> --draft=false
   ```

   This can't be undone: the tag can't move, and the version can't be used again.

Never tag an app release `v<version>`. Swift Package Manager would offer it as a version
of the SDK.

## iOS 2.0 release gates

2.0 is the post-quantum clean break. Before you distribute it through
TestFlight or the App Store, close the device items in the
[post-quantum migration plan's release checklist](design/post-quantum-migration-plan.md#release-checklist)
on two physical iPhones. Then repeat the 1.4 gates below, which still apply.
The 2.0 device items are these:

- Scan a v4 QR code and verify the contact end to end.
- Verify locked-device delivery on all three paths: a running app, a cold
  relaunch while locked, and the notification extension spool.
- Measure ML-DSA-65 sign and verify time, and the notification extension's peak memory while it spools a large commit.
- Exchange a message between the terminal client and the app over a relay.

## iOS 1.4 release gates

Before you distribute the group-chat and device-move build, record a passing
reviewed CI run. Then complete these checks on two physical iPhones. Simulators
cannot reproduce the Multipeer link of a device move, and they cannot test
locked background delivery.

- Create a group and join it through public and private invites. Send and
  receive over the group relay. Remove a member, rotate the group
  capability, and verify that the removed member cannot send or receive.
- Lock a running recipient and verify that messages are durably recorded.
  Relaunch the app cold while locked. Unlock, and verify that relay redelivery
  loses and duplicates no message.
- Move an identity and live group state between unlocked phones. Confirm the
  comparison code on both screens. Verify that the old phone rotates its
  identity, and that the new phone keeps group membership without saved message
  history.
- Interrupt the move at four points: before staging, after staging, during
  source retirement, and after source retirement but before destination
  activation. Reopen both phones and verify either a safe resume or an explicit
  recovery state.
- With the app not running and the phone locked, send several messages. Verify
  that the push runs the notification service extension, which empties the
  relay mailbox. Then unlock and verify that each message appears exactly once.
- Reinstall while a Keychain identity survives. Verify that Pigeon requires an
  explicit fresh start and rotates the identity. It must not silently reuse a
  key whose encrypted session state is missing.

Pigeon still needs an independent security review of its integration before
anyone claims the app is audited or production-secure. See
`SECURITY_MODEL.md`.
