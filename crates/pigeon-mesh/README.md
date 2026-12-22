# pigeon-mesh

`pigeon-mesh` holds the framing around every 1:1 item on a Pigeon relay: a
packet, and the addressed session envelope inside it.

It carries opaque bytes and performs no cryptography. Payloads are already
ciphertext when they reach this crate (see [`pigeon-core`](../pigeon-core)).

This crate is the one definition of the format. Every client links it, so every
platform sends the same bytes. Released apps read these encodings, so they never
change. The name and the packet header date from when Pigeon also delivered over a
Bluetooth mesh, which
[ADR 0020](https://github.com/isaiah-harville/Pigeon/blob/main/docs/adr/0020-pigeon-delivers-only-over-relays.md)
removed. Its only dependency is `getrandom`, for packet ids.

## Modules

Each format is deterministic and has a fixed-width header.

- **`packet`.** `MeshPacket` (`version ‖ ttl ‖ packetID ‖ payload`).
  `MeshPacket::for_relay` gives each copy a fresh id and a TTL of 1. Older apps
  forward a packet with a higher TTL to nearby phones.
- **`envelope`.** The addressed `SessionEnvelope`
  (`version ‖ type ‖ sender ‖ recipient ‖ payload`), carried inside a packet's
  payload. `sender` and `recipient` are 32 bytes each. Clients write
  `ANONYMOUS_SENDER` (all zeros) as the sender (`SessionEnvelope::anonymous`), so
  a relay learns only the recipient's mailbox address.

## Usage

```rust
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};

let envelope = SessionEnvelope::anonymous(EnvelopeType::Pairwise, mailbox, ciphertext);
let bytes = MeshPacket::for_relay(envelope.encode()).encode();

let received = SessionEnvelope::decode(&MeshPacket::decode(&bytes)?.payload)?;
```

Swift reaches the crate through [`pigeon-ffi`](../pigeon-ffi).

## Checks

```sh
cargo fmt --check --manifest-path crates/pigeon-mesh/Cargo.toml
cargo clippy --manifest-path crates/pigeon-mesh/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path crates/pigeon-mesh/Cargo.toml
```

The tests pin the exact bytes of both formats.

## Status

Pre-release and not independently audited.

## License

Mozilla Public License 2.0 (`MPL-2.0`). See [LICENSE](LICENSE). A closed-source
app can link this crate. A modified file stays MPL-2.0, and you must offer its
source with the app.
