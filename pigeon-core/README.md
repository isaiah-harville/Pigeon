# pigeon-core

Pigeon's **end-to-end-encrypted messaging core**. Every chat, 1:1 or group, is
an MLS 1.0 ([RFC 9420](https://www.rfc-editor.org/rfc/rfc9420)) group run by
[OpenMLS](https://github.com/openmls/openmls) on the post-quantum ciphersuite
`0x0051` (`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`): ML-KEM-768 for key
establishment, ML-DSA-65 for signatures, and AES-256-GCM for messages. A 1:1
chat is a group of exactly two. See
[ADR 0002](../docs/adr/0002-post-quantum-only-asymmetric-cryptography.md) and
[ADR 0004](../docs/adr/0004-one-to-one-chats-are-two-member-mls-groups.md).

The key schedule, secret tree, and every primitive come from OpenMLS and the
RustCrypto crates. This crate implements no cryptographic primitive.

## What Pigeon adds on top of MLS

MLS authenticates members by their leaf signature keys, but does not tie a key
to a stable, human-verifiable identity. Pigeon's trust model rests on a
long-term **ML-DSA-65 root key**, verified out of band with a safety number.

- A contact is named by its **member id**: SHA-384 of
  `"pigeon.mls.member-id.v1"` and the 1,952-byte root key, 48 bytes. The QR
  contact card carries the member id, not the key.
- Each MLS leaf carries extension `0xf002`: the root key and the root's
  signature over the leaf signature key. A client accepts a leaf only if its
  root key hashes to the member id it holds for that contact.
- The safety number is derived from the two member ids, so comparing it
  authenticates the chat.

Groups add an authenticated policy (owner, admins, relay capabilities, recovery
keys) in the MLS group context; see
[ADR 0003](../docs/adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).

## Lifecycle of a 1:1 chat

1. Alice scans Bob's card and her core issues a KeyPackage whose leaf names
   Bob's member id as its only peer.
2. Bob's core checks the leaf, creates the two-member group, and replies with a
   Welcome.
3. Alice accepts the Welcome only for her outstanding KeyPackage and only if
   Bob's root key hashes to the member id she scanned. Anything she wrote in the
   meantime goes out.

Every step runs through `PigeonClient` as a transaction: the core persists its
checkpoint before it releases ciphertext or events to the host.

## Layout

| File          | Contents                                                        |
| ------------- | --------------------------------------------------------------- |
| `identity/` | Root identity, ML-DSA-65 keys, MLS identity, contact card, safety number. |
| `pairwise/` | Opens and joins two-member MLS groups for 1:1 chats. |
| `group/` | MLS group engine, policy, coordinator, and recovery. |
| `client/` | Transactional commands, events, and outbound work. |
| `storage/` | Atomic app checkpoints and copy-on-write OpenMLS storage. |
| `wire/` | Bounded protobuf encode/decode for `pigeon.wire.v1`. |
| `error.rs` | `Error`. |

Wire types use the domain schemas under `proto/pigeon/wire/v1/`, so every client
speaks one versioned format.
The crate is `#![forbid(unsafe_code)]` and links no bindings — Swift reaches it
through [`pigeon-ffi`](../pigeon-ffi).

## Checks

```sh
cargo fmt --check --manifest-path pigeon-core/Cargo.toml
cargo clippy --manifest-path pigeon-core/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path pigeon-core/Cargo.toml
```

Behavioral tests live in `tests/`: 1:1 chats in `pairwise_*.rs`, groups in
`group_*.rs`, `client_*.rs`, and `addressed_group_controls.rs`, and the
ciphersuite refusal in `mls_ciphersuite.rs`.

## Status

Pre-release and **not independently audited**. See
[`SECURITY_MODEL.md`](../docs/SECURITY_MODEL.md) for the threat model and the
audit blockers.

## License

**Mozilla Public License 2.0** (`MPL-2.0`). See [LICENSE](LICENSE). Closed
apps can link this crate. The protocol and cryptography stay copyleft per file: a modified
file stays MPL-2.0, and its source must be offered with the app.
