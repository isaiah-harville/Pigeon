# Pigeon

Pigeon is an end-to-end encrypted mesh messaging framework for federated servers.

Pigeon's goal is extreme privacy and security across multiple delivery methods.
Peers can exchange messages locally over a Bluetooth Low Energy mesh and
same-network Wi-Fi, or use federated zero-knowledge relays when they are out of
local range. Messages are end-to-end encrypted regardless of how they travel; no
transport, relay, or mesh hop can read them.

The project is early-stage and pre-audit, but the main architecture is in
place: on-device identity, QR and remote contact-link exchange, encrypted local
storage, BLE mesh delivery, per-contact encrypted sessions, and the first relay
transport all exist. The remaining work is mostly hardening, test depth,
metadata reduction, and product polish.

> **New here?** [**How Pigeon Works**](docs/HOW_IT_WORKS.md) is an illustrated,
> plain-language walkthrough of the whole system — keys, trust, the handshake,
> the ratchet, and every transport.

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

Pigeon sends the *same* end-to-end-encrypted ciphertext over any available
transport (they share one pluggable `Transport` abstraction and run
concurrently):

- **Bluetooth LE mesh** — in-range, offline-capable local delivery with no
  server involved.
- **Local Wi-Fi** — same-network reach and higher bandwidth over Multipeer
  Connectivity, offline-capable and serverless like the BLE mesh.
- **Relay** — for peers who are out of local range and on
  different networks (e.g. cellular). A self-hostable, zero-knowledge mailbox
  forwards ciphertext addressed by public key. It **cannot read messages**, but
  it does see connection metadata (who connects, when). On by default and
  user-controllable; see the security
  model for the trade-off.

> Relays are an intentional federated transport option for remote delivery, not
> a downgrade from the local mesh. They trade some connection metadata for reach;
> message confidentiality and authenticity remain end-to-end.

## Repository Layout

- `Pigeon/` - SwiftUI app and Xcode project.
- `Pigeon/Pigeon/Core/Identity/` - long-term device identity, Keychain storage,
  public key fingerprints, and safety-number derivation.
- `pigeon-core/` - Rust pairwise messaging core (Olm via the audited `vodozemac`
  crate): the identity binding, prekeys, session establishment, and the
  `pigeon.wire.v1` protobuf wire format. The cross-platform messaging core.
- `pigeon-ffi/` - UniFFI bridge crate over `pigeon-core` and `pigeon-mesh`;
  `build-xcframework.sh` builds the Apple XCFramework and generates the Swift
  bindings the app links.
- `pigeon-mesh/` - standalone Rust crate for fragmentation, mesh packets,
  deduplication, TTL, and session envelopes; carries opaque ciphertext only.
- `Pigeon/PigeonFFI/` - Swift package (module `PigeonFFI`) wrapping that
  XCFramework (a `binaryTarget` plus a thin Swift facade); this is what the iOS
  app links for messaging crypto and
  mesh.
- `pigeon-relay/` - Rust zero-knowledge relay server.
- `pigeon-cli/` - terminal client (`pigeon` binary) linking `pigeon-core` and
  `pigeon-mesh` directly.
- `Pigeon/PigeonNotificationService/` - notification service extension that
  moves still-encrypted relay messages onto the phone while it is locked;
  `Pigeon/Shared/` holds the code it shares with the app.
- `docs/` - MkDocs source for design, security, roadmap, and API docs.

## Common Commands

```sh
scripts/check.sh         # fmt, clippy, Rust tests, file length
scripts/check.sh --all   # plus XCFramework, Swift FFI tests, iOS build (macOS)
cargo test --manifest-path pigeon-core/Cargo.toml
cargo test --manifest-path pigeon-mesh/Cargo.toml
cargo test --manifest-path pigeon-ffi/Cargo.toml
bash pigeon-ffi/build-xcframework.sh   # regenerate bindings + XCFramework
swift test --package-path Pigeon/PigeonFFI
xcodebuild -list -project Pigeon/Pigeon.xcodeproj
xcodebuild build -project Pigeon/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS'
cargo test --manifest-path pigeon-relay/Cargo.toml
cargo test --manifest-path pigeon-cli/Cargo.toml
cargo install --locked --path pigeon-cli   # install the terminal client
uv run --group docs mkdocs build --strict
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for review expectations, local tooling,
and the project policy for LLM/agent-assisted work.

## Security Status

This code is not audited and must not be treated as production-secure yet. The
crypto package delegates primitive operations to CryptoKit, but protocol
composition, transport metadata, replay handling, persistence, and UI safety
flows still need careful review.

See [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md).

## License

See [LICENSING.md](LICENSING.md) for the repository license map.
