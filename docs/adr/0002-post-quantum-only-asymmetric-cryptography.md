# 0002. Every asymmetric primitive is post-quantum only

- Status: Accepted
- Date: 2026-12-03

## Context

Pigeon's key agreement and signatures are classical: Olm (Curve25519) for 1:1
chats, MLS suite `0x0001` (X25519, Ed25519) for groups, Ed25519 for identity,
capability, recovery, and coordinator keys, and P-256 key agreement for identity
move. A quantum adversary breaks all of them. Ciphertext recorded today can be
decrypted once such an adversary exists, so waiting until then is too late.

Symmetric primitives are not affected: AES-256-GCM, XChaCha20-Poly1305,
SHA-256/384, and Argon2id keep enough margin against Grover's algorithm.

`vodozemac` has no post-quantum mode. OpenMLS 0.9 and `openmls_rust_crypto`
0.6 implement the ciphersuites from `draft-ietf-mls-pq-ciphersuites`, behind a
feature that `pigeon-core/Cargo.toml` keeps disabled. Their code points are
provisional. ML-DSA comes from RustCrypto's `ml-dsa` crate, which has not been
audited. On the app side, iOS 26 CryptoKit provides `MLDSA65` and `MLKEM768`.

A prototype (two-member group, release build) measured the cost of suite
`0x0051` against today's suite: a 21-byte text message grows from 166 B to
3,411 B, a KeyPackage from 295 B to 11,012 B, a Welcome from 827 B to 19,034 B,
and an add commit from 723 B to 22,192 B. Encrypt and decrypt stay under 0.3 ms.

## Decision

Every asymmetric primitive Pigeon controls is ML-KEM-768 or ML-DSA-65 with no
classical component. Groups and 1:1 chats both run on MLS ciphersuite
`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65` (`0x0051`); a 1:1 chat is a
two-member MLS group, and Olm and `vodozemac` are deleted. Identity, MLS
credential, capability, recovery, and coordinator keys are ML-DSA-65; identity
move uses ML-KEM-768. The `draft-ietf-mls-pq-ciphersuites` feature is enabled
with every OpenMLS crate pinned exactly. The change is a clean break: a new
protocol version, old identities retired with an explicit in-app notice, and
contacts re-verified.

Two exceptions sit outside Pigeon's control and carry no message content.
APNs provider tokens stay ES256 because Apple requires it. TLS to relays uses
the hybrid `X25519MLKEM768` group because the client TLS stacks offer no
ML-KEM-only group; message confidentiality never depends on TLS.

## Alternatives considered

- **Hybrid KEM and signatures (X25519+ML-KEM, Ed25519+ML-DSA)**: rejected by
  product decision. Classical components are treated as insecure, not as a hedge.
- **libsignal (PQXDH + SPQR) for 1:1 chats**: its identity signatures stay
  classical XEdDSA, and it is a git-only dependency next to a second protocol.
- **Keep Olm and add an ML-KEM exchange to its handshake**: designs new
  cryptographic protocol by hand, which `AGENTS.md` forbids.
- **Dual-stack transition**: keeps classical sessions live for a release and
  doubles the protocol surface.
- **Wait for final MLS PQ code points**: leaves today's traffic open to
  harvest-now-decrypt-later for an unknown time.
- **A custom OpenMLS provider on libcrux or aws-lc-rs**: stronger assurance
  (formally verified ML-KEM; FIPS 140-3 validated module) but a crypto provider
  Pigeon would own. Revisit after the migration lands.

## Consequences

- Messages are about 3.3 KB larger, almost all of it the ML-DSA-65 signature
  MLS puts on each message. BLE mesh messages need about 20 fragments instead of 1,
  and group commits need over 100.
- The QR contact card can no longer carry the identity bundle. It carries a
  SHA-384 commitment and relay hints; the bundle is fetched and checked
  against the commitment.
- Provisional code points may change before the RFC. A change is another clean
  break, so the suite id lives in one constant.
- `AGENTS.md` changes: draft OpenMLS features stay disabled except
  `draft-ietf-mls-pq-ciphersuites`; classical asymmetric crates
  (`ed25519-dalek`, `x25519-dalek`, `curve25519-dalek`, `vodozemac`, `p256`) are
  banned in `deny.toml`; CryptoKit `Curve25519` and `P256` are not used for
  protocol keys.
- `ml-dsa` stays unaudited. The cross-implementation test against CryptoKit
  is the interim check, and an audit of it gates any production-ready claim.

## Related records

Later records carry out this decision without changing it:

- [ADR 0003](0003-mls-members-named-by-digest-with-keys-in-the-leaf.md) names MLS
  members by digest, with their keys in the leaf.
- [ADR 0004](0004-one-to-one-chats-are-two-member-mls-groups.md) runs 1:1 chats
  as two-member MLS groups and replaces the contact card described above.
- [ADR 0005](0005-group-welcomes-are-dropped-once-on-the-group-relay.md) stores
  each group Welcome once on the group relay.
