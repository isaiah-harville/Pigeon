# pigeon-mesh

`pigeon-mesh` is Pigeon's mesh layer for any transport. It frames packets,
floods them with a TTL and duplicate suppression, splits and reassembles
messages to fit Bluetooth LE, and wraps each payload in an addressed session
envelope.

It carries opaque bytes and performs no cryptography. Payloads are already
ciphertext when they reach this crate (see [`pigeon-core`](../pigeon-core)).
The mesh reads only the routing headers, so that it can deduplicate, relay,
fragment, and address packets. The layer that decides where a packet goes never
has to be trusted with what is inside it.

This crate is also the one definition of the mesh wire format. Every client
links it, so every platform sends the same bytes without its own framing code.
Its only dependency is `getrandom`, for packet ids.

## Modules

Each wire format is deterministic and has a fixed-width header.

- **`packet`.** The `MeshPacket` envelope
  (`version ‖ ttl ‖ packetID ‖ payload`), a `SeenCache` for duplicate
  suppression, and `MeshRouter`. The router decides whether to deliver a packet
  locally, relay it onward, or both. The TTL limits how far a packet travels,
  and the seen cache stops it from looping.
- **`fragment`.** `Fragmenter` splits a message into pieces that fit a small
  Bluetooth LE MTU. It refuses a message over the mesh limit, and that message
  travels by relay instead.
- **`reassembly`.** `Reassembler` rebuilds messages from the fragments of every
  link, in any order and with duplicates. It caps the message size, the
  incomplete messages per link and in total, and the buffered bytes. It drops
  an incomplete message after 30 seconds with no new fragment.
- **`limits`.** Those numbers, in one place. The app reads them over the FFI.
- **`envelope`.** The addressed `SessionEnvelope`
  (`version ‖ type ‖ sender ‖ recipient ‖ payload`), carried inside a packet's
  payload, so that a device can relay for a pair it has no chat with. `sender`
  and `recipient` are 32 bytes each. Clients write `ANONYMOUS_SENDER` (all
  zeros) as the sender (`SessionEnvelope::anonymous`), so a relay or a nearby
  device learns only the recipient: the mailbox address for a 1:1 item. A `GroupMls` envelope's recipient is a group id, as an
  untrusted routing hint.

## Usage

```rust
use pigeon_mesh::{MeshRouter, MeshPacket};

let mut router = MeshRouter::new(/* default_ttl */ 5, /* seen_capacity */ 512);

// Wrap a ciphertext payload in a new packet to broadcast.
let packet = router.originate(ciphertext);
let bytes = packet.encode();

// Decode a received packet, and let the router decide what to do with it.
let reception = router.ingest(MeshPacket::decode(&bytes)?);
if let Some(payload) = reception.deliver { /* hand it to the session layer */ }
if let Some(relay) = reception.relay { /* rebroadcast it on every link */ }
```

The transport driver (CoreBluetooth on iOS) lives in the app and feeds bytes
through this crate. Swift reaches the crate through
[`pigeon-ffi`](../pigeon-ffi).

## Checks

```sh
cargo fmt --check --manifest-path pigeon-mesh/Cargo.toml
cargo clippy --manifest-path pigeon-mesh/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path pigeon-mesh/Cargo.toml
```

Each module has its own behavioral tests. They cover framing round trips, TTL
expiry, duplicate suppression, fragmentation with reordered and duplicated
fragments, and the reassembly limits.

## Status

Pre-release and not independently audited. A device that relays mesh traffic
cannot read it, but it sees who broadcasts, when, and how much.
[`SECURITY_MODEL.md`](../docs/SECURITY_MODEL.md) tracks the work to reduce
that metadata.

## License

Mozilla Public License 2.0 (`MPL-2.0`). See [LICENSE](LICENSE). A closed-source
app can link this crate. The wire format and network code stay copyleft file by
file. A modified file stays MPL-2.0, and you must offer its source with the
app.
