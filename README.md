# Pigeon

Pigeon is an end-to-end encrypted messaging framework for federated servers.

Peers exchange messages over federated zero-knowledge relays. A relay stores
ciphertext until the recipient fetches it, and cannot read a message.

The project is pre-release and has not been independently audited.
[How Pigeon works](docs/HOW_IT_WORKS.md) is an illustrated walkthrough of keys,
trust, opening a chat, message keys, groups, attachments, edits and receipts,
link previews, blocking, and relays.

## Clients

- **iPhone app** (`apps/ios/`): 1:1 and group chats over relays, and delivery
  while the phone is locked.
  It sends photos, videos, and files, edits and deletes for everyone, read
  receipts, typing indicators, reactions, and link previews built by the
  sender. Chats can be muted, pinned, archived, and searched on the phone, and
  blocking someone also covers the groups you share. You can link several iPhones,
  iPads, and Macs, and a new one can ask for your old messages.
- **Terminal client** (`crates/pigeon-cli/`): direct messages and files over relays
  from macOS, Linux, or Windows, interoperable with the app, with edits,
  deletes for everyone, and read receipts. See the
  [terminal client guide](docs/terminal-client.md).
- **Embedding SDK** (`crates/pigeon-client/`, `sdks/swift/`,
  `sdks/python/`): 1:1 chats, groups, invite links, attachments, edits,
  deletes, read receipts, and typing over relays, for a Rust, Swift, or Python
  app. Add the Swift package to an iPhone, iPad, or Mac app by this repository's URL,
  from version 3.0.0 on ([how](crates/pigeon-client/docs/swift.md#add-the-package), also before
  3.0.0 is out). The Rust and Python packages are not published yet. See
  [Embed Pigeon in your app](docs/pigeon-client/index.md).

## Project sites

- Main site: [pigeonwire.app](https://pigeonwire.app/)
- Documentation: [docs.pigeonwire.app](https://docs.pigeonwire.app/)
- Support: [pigeonwire.app/support](https://pigeonwire.app/support/)
- Privacy policy: [pigeonwire.app/privacy-policy](https://pigeonwire.app/privacy-policy/)

## How devices reach each other

Every message goes through a relay, a mailbox you can host yourself. It holds
ciphertext addressed by a hash of a public key, so the two phones never have to
be online at the same time. A relay cannot read messages, but it sees connection
metadata such as who connects and when. A new install uses the official relay.
You can turn it off and use your own. With every relay off you receive no
messages. The [security model](docs/SECURITY_MODEL.md) §6.1 covers the tradeoff,
and [Host a relay](docs/host-a-relay.md) shows how to run one.

## Repository layout

- `apps/ios/`: the Xcode project with the SwiftUI app, its extensions, and its
  tests, and the `PigeonFFI` Swift package it links.
- `sdks/swift/`, `sdks/python/`: the `PigeonClientSDK` Swift package and the
  `pigeonwire` Python package.
- `crates/pigeon-core/`, `crates/pigeon-mesh/`: the Rust messaging core, and
  the framing around every relay item.
- `crates/pigeon-ffi/`: the UniFFI bridge that builds the app's XCFramework.
- `crates/pigeon-relay/`, `crates/pigeon-cli/`: the relay server and the
  terminal client.
- `crates/pigeon-client/`: the headless client library the terminal client and
  the SDKs are built on.
- `crates/pigeon-e2e/`: the end-to-end test harness that `scripts/e2e.sh` runs.
- `crates/pigeon-core/proto/`: the protobuf wire schema.
- `proto/relay/`: the golden relay frames the relay and the client test against.
- `proto/content/`: the golden chat content the client tests against.
- `docs/`: the Zensical source for [docs.pigeonwire.app](https://docs.pigeonwire.app/).
- `formal/`: ProVerif models of Pigeon's own protocol steps.

[AGENTS.md](AGENTS.md#repository-map-where-things-live) has the detailed map.

## Common commands

```sh
scripts/check.sh         # xfmt (every linter, formatter, and ban) and the Rust and Go tests
scripts/check.sh --all   # plus the XCFramework, Swift FFI and SDK tests, iOS build, app tests compiled (macOS)
cargo test --manifest-path crates/pigeon-core/Cargo.toml
cargo test --manifest-path crates/pigeon-mesh/Cargo.toml
cargo test --manifest-path crates/pigeon-ffi/Cargo.toml
bash crates/pigeon-ffi/build-xcframework.sh   # regenerate bindings + XCFramework
swift test --package-path apps/ios/PigeonFFI
xcodebuild -list -project apps/ios/Pigeon.xcodeproj
xcodebuild build -project apps/ios/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS'
cargo test --manifest-path crates/pigeon-relay/Cargo.toml
cargo test --manifest-path crates/pigeon-client/Cargo.toml
cargo test --manifest-path crates/pigeon-cli/Cargo.toml
cargo install --locked --path pigeon-cli   # install the terminal client
scripts/e2e.sh                # end-to-end suite against a real relay (needs uv)
uv run --group docs zensical build --strict
scripts/verify-protocols.sh   # ProVerif models of Pigeon's protocol steps (needs OCaml)
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for review expectations, local tooling,
and the project policy for work assisted by LLMs and agents.

## Security status

This code is not audited and must not be treated as production-secure yet.
Every asymmetric primitive is post-quantum. 1:1 and group chats both use MLS
through OpenMLS on suite `0x0051` (ML-KEM-768, ML-DSA-65, AES-256-GCM). The
suite's code points are still provisional, and the Rust ML-DSA-65 crate is not
audited. Pigeon's identity binding, wire formats, transports, persistence, and
UI safety flows are project code that still needs independent review.

[formal/](formal/README.md) holds ProVerif models of each protocol step
Pigeon adds on top of MLS: first contact, relay mailbox ownership, Welcome
drops, invite links, the group relay's capabilities, registration, coordinator
receipts, and recovery, the identity move, attachments, edits and receipts,
and sealed sender. They prove authentication, secrecy, replay, and
unlinkability properties against an
attacker who controls the network and, in most models, every relay, assuming
the primitives are secure. They do not cover the implementation.

See [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md).

## License

The SDK path (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-client`,
`sdks/swift`, `sdks/python`, the protobuf schema in
`crates/pigeon-core/proto/`, and the `formal/` models) is MPL-2.0. The relay, the terminal client, and the `pigeon-e2e`
harness are AGPL-3.0-only. The iOS app is source-available. See
[LICENSING.md](LICENSING.md) for the repository license map.
