# Security review and audit readiness

[Security Model](SECURITY_MODEL.md) covers identity, cryptography, transport, and relay behavior.

## 7. Attacker Model

**Assume an attacker can:**
- Observe, record, replay, delay, drop, and reorder Bluetooth traffic.
- Operate or compromise relay devices in the mesh.
- **Operate or compromise an internet relay server** (relay delivery is on by
  default): observe connection metadata — client IP/endpoints, timing, sizes,
  and that a sender is delivering to mailbox address X — and drop, delay, or replay
  ciphertext. The relay **cannot** read content, impersonate a peer, or forge a
  trusted session.
- Operate a group's MLS coordinator: reorder, replay, equivocate about, withhold,
  or drop candidate commits and ciphertext. Signed receipts plus client-side MLS
  and policy verification protect integrity; availability remains attackable.
- Attempt pairing/identity impersonation and MITM.
- Tamper with any unauthenticated protocol field.
- Read app logs, crash reports, and unprotected on-disk state.
- Perform traffic analysis (timing, sizes, presence) on local radio.

**Assume an attacker cannot:**
- Break ML-KEM-768, ML-DSA-65, AES-256-GCM, XChaCha20-Poly1305, SHA-2, or
  HKDF, even with a large quantum computer. The relay TLS and APNs exceptions
  (classical components, no message content) are outside this claim.
- Extract Keychain items from an uncompromised, locked device.
- Recover plaintext from a non-compromised endpoint after decryption.
- Defeat an out-of-band safety-number comparison performed honestly by users.

---

## 8. Known Limitations

- **Metadata is exposed.** BLE advertisements, packet timing, sizes, and mesh
  routing reveal communication patterns. No padding/cover traffic yet.
- **Relay metadata (on by default).** An internet relay sees endpoints, timing,
  sizes, and sender→mailbox-address mappings — never content. Sealed-sender,
  padding, and Tor routing to blunt this are planned, not implemented. Local
  transports avoid relay metadata; relay transports provide remote reach.
- **Endpoint trust.** A compromised/unlocked device defeats all guarantees.
- **No audit** (see below).
- **MLS integration is not audited.** OpenMLS supplies the protocol machinery,
  but Pigeon's identity binding, policy extension, coordinator protocol,
  transactional storage, and host event reduction remain project code requiring
  independent review and adversarial interoperability testing.
- **Key zeroization is limited at the FFI seam.** OpenMLS and `ml-dsa` zeroize
  their own secrets, but the core checkpoint (MLS epoch secrets, KeyPackage
  private keys, invite inbox seeds) crosses the UniFFI boundary as plain bytes
  before the app seals it at rest, and those transient copies are not explicitly
  wiped (§5.6).
- **Two classical exceptions.** APNs provider tokens are ES256 and relay TLS is
  hybrid `X25519MLKEM768`. Neither carries message content
  ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).

---

## Audit Readiness — Pre-Audit Notes

**Pigeon has NOT undergone an independent security audit.** No "secure" or
"private" claim should be treated as verified until it has. This section lists
what an auditor should examine and what must be resolved first. It is the
authoritative to-do list for reaching audit readiness.

### Audit scope: post-quantum release
These are new or unusual, and none has had outside review.
1. **RustCrypto `ml-dsa` (0.1.1) is unaudited.** It signs and verifies every
   ML-DSA-65 signature in `pigeon-core` (and so in `pigeon-client` and the
   terminal client), the relay, and OpenMLS. The interim evidence is a test
   (`PigeonMLDSAInteropTests`) that CryptoKit `MLDSA65` and `ml-dsa` verify each
   other's signatures. NIST ACVP vectors are not yet run. An audit of it gates
   any production-ready claim.
2. **Provisional MLS code points.** Suite `0x0051`
   (`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`) comes from
   `draft-ietf-mls-pq-ciphersuites`, enabled through the OpenMLS feature of the
   same name with every OpenMLS crate pinned exactly. A different value in the
   final RFC is another clean break.
3. **Hand-rolled OpenMLS storage codec.** `pigeon-core/src/storage/openmls_codec.rs`
   transcodes OpenMLS's JSON values into a compact binary form
   ([ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md)).
   Check that it is lossless, that its encoded length depends only on shape and
   not on secret bytes, and that malformed input fails closed.
4. **Hand-rolled WebSocket upgrade in the relay.** `pigeon-relay/src/socket/handshake.rs`
   and `LimitedRead` in `pigeon-relay/src/socket/inbound.rs` replace axum's
   upgrade so a group socket accepts only small frames until it authenticates.
   Check the handshake checks and the pre-auth and post-auth frame limits.
5. **Welcome drops** ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
   Anyone holding a 256-bit locator can fetch a drop before joining. Check the
   locator notice (SHA-256 under `pigeon/welcome-drop/v1`, sealed to an invite
   joiner's reply inbox), the relay's size, count, read, and expiry bounds, and
   that a swapped or altered drop only stops the join.
6. **1:1 chats as two-member MLS groups**
   ([ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md)). Check
   the member-id check on KeyPackages and Welcomes, the crossing-KeyPackage
   rule, and replay of KeyPackages and Welcomes against the per-peer issue time.
7. **Identity upgrade and move.** The classical-identity notice must delete
   nothing before explicit confirmation and owner authentication, and must never
   reinterpret an Ed25519 seed as an ML-DSA-65 seed. The phone-to-phone move runs
   an ML-KEM-768 handshake with HKDF-SHA256 and AES-GCM frames.

Items 5 and 6, card updates, relay mailbox ownership, and group relay
capabilities across a replacement have ProVerif models in
[`formal/`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md). Check that each model matches the code it names, and that its
assumptions hold: ideal primitives, an abstracted MLS, and the issue-time rule
written as a restriction. The models leave out compromise, privacy, invite
mailboxes, identity move, and group policy.

### Should-address
8. **Skipped-key DoS bound.** A receiver keeps keys for up to 64 earlier messages
   per sender and refuses a message more than 1,000 ahead. Review the memory cost
   under adversarial gaps, including at 128 members.
9. **Key lifetime & zeroization.** ⚠️ **Partially addressed** (§5.6): OpenMLS
   and `ml-dsa` zeroize their own secret material. Still open on the Pigeon side:
   the core checkpoint crosses the FFI boundary as plain bytes before it is
   sealed at rest, so minimizing and wiping those transient copies remains.
10. **Constant-time comparisons.** ⚠️ **Partially addressed** (§5.6): AEAD tag
    checks and signature verification run inside OpenMLS, `ml-dsa`, and
    CryptoKit. The member-id check compares public values and is an ordinary
    comparison (documented).
11. **Logging discipline.** Guarantee no key material, plaintext, or
    safety-relevant state reaches logs, crash reports, previews, or test output.
12. **Keychain access control.** Consider biometric/passcode gating
    (`SecAccessControl`) for identity-key use.
13. **At-rest storage.** Encryption key derivation, ephemeral-mode guarantees,
    and secure deletion.

### Metadata / traffic analysis (design-level)
14. **Padding & cover traffic** to blunt size/timing analysis.
15. **Advertisement/identifier rotation** to limit device tracking over BLE.
16. **Relay metadata minimization.** Sealed-sender addressing (so the relay
    cannot see the sender), uniform padding, and optional Tor routing to hide
    client IPs. A first-contact KeyPackage carries the sender's root key in the
    clear to the recipient's mailbox (§5.7).

### Relay transport (on by default; users can turn it off)
17. **Relay stays zero-knowledge.** Verify the relay only ever handles opaque
    ciphertext addressed by a digest of the recipient's key, with no field it can
    use to read, link, or tamper with content beyond drop/delay/replay.
18. **Replay/freshness across the relay.** Store-and-forward over a relay must
    not widen the KeyPackage, Welcome, or message replay surface (ties to item 6).
19. **Relay abuse & retention.** ⚠️ **Partially addressed.** Storage is
    bounded on every axis: per-envelope size, per-mailbox queue depth, mailbox
    count (`PIGEON_RELAY_MAX_MAILBOXES`), a global ciphertext ceiling
    (`PIGEON_RELAY_MAX_TOTAL_BYTES`, enforced by evicting from the *largest*
    mailbox so a flooder pays for its own pressure), age expiry, a bounded
    per-subscriber outbound channel (a backed-up reader is skipped, never
    buffered), a relay-wide inbound byte budget for authenticated group sockets
    (`PIGEON_RELAY_MAX_INBOUND_BYTES`), and per-mailbox / total caps on
    registered push tokens. Still open: deposits remain authentication-free by
    design, so there is no per-sender rate limit — a flooder can still consume
    its own share of the ceiling and force eviction churn. No plaintext, keys,
    or linkable logs server-side.
20. **Transport authenticity.** A malicious relay must not be able to forge
    "delivered" state or inject packets that bypass mesh dedup/auth.

### What an auditor should focus on
- The audit scope items above, first.
- Pigeon's *use* of OpenMLS: the `pigeon-core` client API and transactions, the
  protobuf wire encode/decode, and the UniFFI bridge, rather than re-auditing
  MLS itself.
- Domain separation of Pigeon's own derived values (member id, root binding
  signature, mailbox address and challenge, safety number, Welcome drop hash).
- The member-id binding and the trust-establishment UX.
- That every field influencing decryption, trust, routing, or replay is
  authenticated.

---

## Contributor Review Checklist

- Are all fields influencing decryption, trust, routing, or replay authenticated?
- Are all derived keys domain-separated by protocol context?
- Is any private material logged, serialized, previewed, or emitted in tests?
- Does the change preserve identity continuity and keep resets explicit?
- Are replay, out-of-order, and dropped-message paths tested?
- Does the UI avoid implying a peer is verified before safety-number comparison?
- Does transport/mesh code treat all Bluetooth metadata as public?
- Does new crypto use an audited library rather than implement primitives?
- Does the change keep every asymmetric primitive post-quantum? `scripts/check.sh`
  refuses classical crates and CryptoKit key types, but not a classical
  algorithm reached another way.
