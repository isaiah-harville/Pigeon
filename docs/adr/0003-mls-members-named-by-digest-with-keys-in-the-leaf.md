# 0003. MLS members are named by digest, with their keys in the leaf

- Status: Accepted
- Date: 2026-12-04

## Context

Suite `0x0051` makes every member key ML-DSA-65 (1,952 B) and every signature
3,309 B. Pigeon's group policy listed each member's root, capability, and
recovery keys and a member-keys signature, and rode in the MLS group context.
Each MLS credential held the root key, the MLS key, and the root's binding
signature.

OpenMLS's memory storage keeps a copy of the serialized group context for the
current epoch and each retained past epoch (Pigeon keeps 8), plus every
member's credential and keys for each past epoch. It writes every value as
JSON, which costs about 3.6 bytes per byte. For a 128-member group, measured in
a release build with `pigeon-core/tests/group_sizes.rs`:

| Owner's OpenMLS checkpoint | Before | After this decision |
| --- | --- | --- |
| Right after creation | 24.4 MB | 2.55 MB |
| After 9 more commits (8 past epochs held) | 104.4 MB | 6.07 MB |

104 MB exceeds the 64 MiB client checkpoint limit, and the app writes the
checkpoint on every save. Each policy commit also carried the whole 1.69 MB
policy.

## Decision

1. **The MLS credential is the member id**: SHA-384 of
   `"pigeon.mls.member-id.v1"` and the member's ML-DSA-65 root key, 48 bytes.
   Past epochs keep only this, not the root key and signatures.
2. **The member's keys ride in leaf extension `0xf002`**: the root key, the
   root's signature over the leaf's ML-DSA-65 signature key, and the member's
   group capability and recovery keys with their member-keys signature. Only
   the current tree holds leaves. A leaf is accepted only when its credential
   is its root key's member id and the binding signature verifies over the
   leaf's own signature key.
3. **The group context carries the policy with members named by id.** Every
   time a client reads the policy (create, join, restore, merge), it rebuilds
   the full policy from the context and the verified leaves. Every listed id
   needs exactly one leaf and every leaf a listed id; member-keys signatures
   are checked against the owner as before. A member can verify the whole
   roster from the tree it already holds, so no trust moves outside MLS.
4. **The OpenMLS checkpoint is stored in a compact binary form.** Each JSON
   value OpenMLS writes is transcoded losslessly, packing byte arrays raw. The
   encoded length depends only on the value's shape, not on secret bytes. No
   maintained crate transcodes `serde_json` values with packed byte arrays,
   so `pigeon-core/src/storage/openmls_codec.rs` is a deliberate hand-rolled
   codec of about 100 lines, covered by round-trip and malformed-input tests.
5. **MLS objects on any other suite are refused** with
   `Error::UnsupportedCiphersuite`.

## Consequences

- Application content still names the sender's full root key, so a message
  from a member removed after sending still authenticates against its
  credential digest. That keeps an application message at 5,504 B.
- Pigeon's per-leaf data (root key, two signatures, two group keys, about
  12.5 KB) is the floor on top of MLS's own (ML-KEM-768 key, ML-DSA-65 key,
  leaf signature, about 6.4 KB). A 128-member Welcome is 2.60 MB and cannot go
  below about 1.65 MB without dropping the root binding.
- With 8 retained past epochs, OpenMLS itself keeps 8 × 128 × 3.2 KB of member
  keys, about 3.3 MB. A 128-member owner checkpoint in steady state therefore
  stays above about 5.3 MB however Pigeon encodes its own data. Lowering that
  floor means retaining fewer past epochs, which is a product decision.
- Policy decode and restore verify 128 leaf bindings and 128 member-keys
  signatures, about 15 ms per read at 57 µs per verification.
