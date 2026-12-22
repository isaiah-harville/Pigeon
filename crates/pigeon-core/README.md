# pigeon-core

`pigeon-core` is Pigeon's end-to-end encrypted messaging core. Every chat, 1:1
or group, is an MLS 1.0 ([RFC 9420](https://www.rfc-editor.org/rfc/rfc9420))
group. [OpenMLS](https://github.com/openmls/openmls) runs it on the
post-quantum ciphersuite `0x0051`
(`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`), which uses ML-KEM-768 for key
establishment, ML-DSA-65 for signatures, and AES-256-GCM for messages. A 1:1
chat is a group of exactly two. See
[ADR 0002](../../docs/adr/0002-post-quantum-only-asymmetric-cryptography.md) and
[ADR 0004](../../docs/adr/0004-one-to-one-chats-are-two-member-mls-groups.md).

The key schedule, the secret tree, and every primitive come from OpenMLS and
the RustCrypto crates. This crate implements no cryptographic primitive.

## What Pigeon adds to MLS

MLS authenticates members by their leaf signature keys, but it does not tie a
key to a stable identity that a person can verify. Pigeon's trust model rests
on a long-term ML-DSA-65 root key, which users verify out of band with a
safety number.

- A contact is named by its member id. The member id is the SHA-384 hash of
  `"pigeon.mls.member-id.v1"` and the 1,952-byte root key, so it is 48 bytes.
  The QR contact card carries the member id, not the key.
- Each MLS leaf carries extension `0xf002`, which holds the root key and the
  root key's signature over the leaf signature key. A client accepts a leaf
  only if its root key hashes to the member id that the client holds for that
  contact.
- The safety number comes from the two member ids, so comparing it
  authenticates the chat.

Groups also keep an authenticated policy in the MLS group context. The policy
names the owner, the admins, the relay capabilities, and the recovery keys. See
[ADR 0003](../../docs/adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).

## How a 1:1 chat opens

1. Alice scans Bob's card. Her core issues a KeyPackage whose leaf names Bob's
   member id as its only peer.
2. Bob's core checks the leaf, creates the two-member group, and replies with a
   Welcome.
3. Alice accepts the Welcome only if it answers her outstanding KeyPackage and
   Bob's root key hashes to the member id she scanned. Then her core sends
   anything she wrote while she waited.

Each step runs through `PigeonClient` as a transaction. The core persists its
checkpoint before it releases ciphertext or events to the host.

## Layout

| Path | Contents |
| --- | --- |
| `identity/` | Root identity, ML-DSA-65 keys, MLS identity, contact card, and safety number. |
| `pairwise/` | Opening and joining the two-member MLS groups of 1:1 chats. |
| `group/` | The MLS group engine, policy, coordinator, and recovery. |
| `client/` | Transactional commands, events, and outbound work. |
| `directory/` | A host directory's signed device lists, and the persons they describe (ADR 0018). |
| `storage/` | Atomic app checkpoints and copy-on-write OpenMLS storage. |
| `wire/` | Bounded protobuf encoding and decoding for `pigeon.wire.v1`. |
| `error.rs` | `Error`. |

The wire types use the schemas under `proto/pigeon/wire/v1/`, so every client
speaks one versioned format. The crate is `#![forbid(unsafe_code)]` and links
no bindings. Swift reaches it through [`pigeon-ffi`](../pigeon-ffi).

## Checks

```sh
cargo fmt --check --manifest-path crates/pigeon-core/Cargo.toml
cargo clippy --manifest-path crates/pigeon-core/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path crates/pigeon-core/Cargo.toml
```

The behavioral tests live in `tests/`:

- 1:1 chats in `pairwise_*.rs`.
- Groups in `group_*.rs`, `client_*.rs`, and `addressed_group_controls.rs`.
- The refusal of other ciphersuites in `mls_ciphersuite.rs`.

## Status

Pre-release and not independently audited. See
[`SECURITY_MODEL.md`](../../docs/SECURITY_MODEL.md) for the threat model and what
blocks an audit.

## License

Mozilla Public License 2.0 (`MPL-2.0`). See [LICENSE](LICENSE). A closed-source
app can link this crate. The protocol and cryptography code stays copyleft
file by file. A modified file stays MPL-2.0, and you must offer its source with
the app.
