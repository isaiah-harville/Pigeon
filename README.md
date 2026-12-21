# Pigeon

Pigeon is an end-to-end encrypted mesh messaging framework for federated servers.

Peers exchange messages over a Bluetooth Low Energy mesh and same-network
Wi-Fi when they are nearby, and over federated zero-knowledge relays when they
are not. Every transport carries the same end-to-end ciphertext, so no
transport, relay, or mesh hop can read a message.

The project is pre-release and has not been independently audited.
[How Pigeon works](docs/HOW_IT_WORKS.md) is an illustrated walkthrough of keys,
trust, opening a chat, message keys, groups, attachments, edits and receipts,
link previews, blocking, and every transport.

## Clients

- **iPhone app** (`Pigeon/`): 1:1 chats over the Bluetooth mesh, local Wi-Fi,
  and relays, group chats over relays, and delivery while the phone is locked.
  It sends photos, videos, and files, edits and deletes for everyone, read
  receipts, typing indicators, reactions, and link previews built by the
  sender. Chats can be muted, pinned, archived, and searched on the phone, and
  blocking someone also covers the groups you share.
- **Terminal client** (`pigeon-cli/`): direct messages and files over relays
  from macOS, Linux, or Windows, interoperable with the app, with edits,
  deletes for everyone, and read receipts. See the
  [terminal client guide](docs/terminal-client.md).
- **Embedding SDK** (`pigeon-client/`, `Pigeon/PigeonClientSDK/`,
  `sdks/python/`): 1:1 chats, groups, invite links, attachments, edits,
  deletes, read receipts, and typing over relays, for a Rust, Swift, or Python
  app. The Swift and Python SDKs do not send attachments yet. None of them is
  published yet. See
  [Embed Pigeon in your app](docs/pigeon-client/index.md).

## Project sites

- Main site: [pigeonwire.app](https://pigeonwire.app/)
- Documentation: [docs.pigeonwire.app](https://docs.pigeonwire.app/)
- Support: [pigeonwire.app/support](https://pigeonwire.app/support/)
- Privacy policy: [pigeonwire.app/privacy-policy](https://pigeonwire.app/privacy-policy/)

## How devices reach each other

The transports run at the same time and carry the same ciphertext:

- **Bluetooth LE mesh.** Local delivery in range, with no server and no
  internet connection.
- **Local Wi-Fi.** Same-network delivery over Multipeer Connectivity, also
  with no server.
- **Relay.** Delivery to peers on other networks, such as cellular. A mailbox
  you can host yourself forwards ciphertext addressed by a hash of a public key.
  It cannot read messages, but it sees connection metadata such as who connects
  and when. Relays are on by default and can be turned off. The
  [security model](docs/SECURITY_MODEL.md) §6.1 covers the tradeoff, and
  [Host a relay](docs/host-a-relay.md) shows how to run one.

## Repository layout

- `Pigeon/`: the SwiftUI app, its notification service extension, the
  `PigeonFFI` Swift package, and the `PigeonClientSDK` Swift package.
- `pigeon-core/`, `pigeon-mesh/`: the Rust messaging core and mesh crates.
- `pigeon-ffi/`: the UniFFI bridge that builds the app's XCFramework.
- `pigeon-relay/`, `pigeon-cli/`: the relay server and the terminal client.
- `pigeon-client/`: the headless client library the terminal client and the
  Swift SDK are built on.
- `pigeon-e2e/`: the end-to-end test harness that `scripts/e2e.sh` runs.
- `pigeon-core/proto/`: the protobuf wire schema.
- `proto/relay/`: the golden relay frames the relay, the client, and the app test against.
- `docs/`: the Zensical source for [docs.pigeonwire.app](https://docs.pigeonwire.app/).
- `formal/`: ProVerif models of Pigeon's own protocol steps.

[AGENTS.md](AGENTS.md#repository-map-where-things-live) has the detailed map.

## Common commands

```sh
scripts/check.sh         # fmt, clippy, Rust tests, file length, crypto bans
scripts/check.sh --all   # plus both XCFrameworks, Swift FFI and SDK tests, iOS build (macOS)
cargo test --manifest-path pigeon-core/Cargo.toml
cargo test --manifest-path pigeon-mesh/Cargo.toml
cargo test --manifest-path pigeon-ffi/Cargo.toml
bash pigeon-ffi/build-xcframework.sh   # regenerate bindings + XCFramework
swift test --package-path Pigeon/PigeonFFI
xcodebuild -list -project Pigeon/Pigeon.xcodeproj
xcodebuild build -project Pigeon/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS'
cargo test --manifest-path pigeon-relay/Cargo.toml
cargo test --manifest-path pigeon-client/Cargo.toml
cargo test --manifest-path pigeon-cli/Cargo.toml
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
`Pigeon/PigeonClientSDK`, `sdks/python`, the protobuf schema in
`pigeon-core/proto/`, and the `formal/` models) is MPL-2.0. The relay, the terminal client, and the `pigeon-e2e`
harness are AGPL-3.0-only. The iOS app is source-available. See
[LICENSING.md](LICENSING.md) for the repository license map.
