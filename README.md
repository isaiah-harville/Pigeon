# Pigeon

Pigeon is an end-to-end encrypted mesh messaging framework for federated servers.

Peers exchange messages over a Bluetooth Low Energy mesh and same-network
Wi-Fi when they are nearby, and over federated zero-knowledge relays when they
are not. Every transport carries the same end-to-end ciphertext, so no
transport, relay, or mesh hop can read a message.

The project is pre-release and has not been independently audited.
[How Pigeon Works](docs/HOW_IT_WORKS.md) is an illustrated walkthrough of keys,
trust, opening a chat, message keys, groups, and every transport.

## Clients

- **iPhone app** (`Pigeon/`): direct and group chats over the Bluetooth mesh,
  local Wi-Fi, and relays, with delivery while the phone is locked.
- **Terminal client** (`pigeon-cli/`): direct messages over relays from macOS,
  Linux, or Windows, interoperable with the app. See the
  [Terminal Client guide](docs/terminal-client.md).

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
- **Relay.** Delivery to peers on other networks, such as cellular. A
  self-hostable mailbox forwards ciphertext addressed by a hash of a public key. It cannot
  read messages, but it sees connection metadata such as who connects and when.
  Relays are on by default and can be turned off. The
  [security model](docs/SECURITY_MODEL.md) §6.1 covers the tradeoff, and [Host a Relay](docs/host-a-relay.md) shows how to
  run one.

## Repository layout

- `Pigeon/`: the SwiftUI app, its notification service extension, and the
  `PigeonFFI` Swift package.
- `pigeon-core/`, `pigeon-mesh/`: the Rust messaging core and mesh crates.
- `pigeon-ffi/`: the UniFFI bridge that builds the app's XCFramework.
- `pigeon-relay/`, `pigeon-cli/`: the relay server and the terminal client.
- `pigeon-client/`: the headless client library the terminal client is built on.
- `docs/`: the Zensical source for [docs.pigeonwire.app](https://docs.pigeonwire.app/).
- `formal/`: ProVerif models of Pigeon's own protocol steps.

[AGENTS.md](AGENTS.md#repository-map-where-things-live) has the detailed map.

## Common commands

```sh
scripts/check.sh         # fmt, clippy, Rust tests, file length, crypto bans
scripts/check.sh --all   # plus XCFramework, Swift FFI tests, iOS build (macOS)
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
uv run --group docs zensical build --strict
scripts/verify-protocols.sh   # ProVerif models of Pigeon's protocol steps (needs OCaml)
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for review expectations, local tooling,
and the project policy for LLM/agent-assisted work.

## Security status

This code is not audited and must not be treated as production-secure yet.
Every asymmetric primitive is post-quantum: 1:1 and group chats both use MLS
through OpenMLS on suite `0x0051` (ML-KEM-768, ML-DSA-65, AES-256-GCM). The
suite's code points are still provisional, and the Rust ML-DSA-65 crate is not
audited. Pigeon's identity binding, wire formats, transports,
persistence, and UI safety flows are project code that still needs independent
review.

[formal/](formal/README.md) holds ProVerif models of first contact, relay
mailbox ownership, and Welcome drops. They prove authentication, secrecy, and
replay properties against an attacker who controls every relay, assuming the
primitives are secure. They do not cover the implementation.

See [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md).

## License

The SDK crates (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-client`)
and the protobuf schema are MPL-2.0. The relay and the terminal client are
AGPL-3.0-only. The iOS app is source-available. See
[LICENSING.md](LICENSING.md) for the repository license map.
