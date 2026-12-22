# Security review and audit readiness

The [Security Model](SECURITY_MODEL.md) covers identity, cryptography,
transport, and relay behavior. This page continues its numbering.

## 7. Attacker model

**Assume an attacker can do the following:**

- Observe, record, replay, delay, drop, and reorder Bluetooth traffic.
- Run or compromise relay devices in the mesh.
- **Run or compromise an internet relay server.** Relay delivery is on by
  default. The relay operator sees connection metadata: client IP addresses
  and endpoints, timing, sizes, and that a sender is delivering to mailbox
  address X. The operator can drop, delay, or replay ciphertext. The relay
  can't read content, impersonate a peer, or forge a trusted session.
- Run a group's MLS coordinator, and reorder, replay, withhold, or drop
  candidate commits and ciphertext, or tell members different stories about
  them. Signed receipts and client-side MLS and policy checks protect
  integrity. Availability can still be attacked.
- Try to impersonate a person during pairing, or sit in the middle of a pairing.
- Tamper with any unauthenticated protocol field.
- Read app logs, crash reports, and unprotected state on disk.
- Analyze timing, sizes, and presence on local radio.

**Assume an attacker can't do the following:**

- Break ML-KEM-768, ML-DSA-65, AES-256-GCM, XChaCha20-Poly1305, SHA-2, or
  HKDF, even with a large quantum computer. This claim leaves out the relay TLS
  and APNs exceptions, which have classical components and carry no message
  content.
- Extract Keychain items from a locked device that isn't compromised.
- Recover plaintext from an endpoint that isn't compromised, after decryption.
- Defeat a safety-number comparison that two people do honestly out of band.

---

## 8. Known limitations

- **Metadata is exposed.** BLE advertisements, packet timing, sizes, and mesh
  routing show who communicates and when. There is no padding or cover traffic
  yet.
- **Relay metadata.** Relay delivery is on by default. An internet relay sees
  endpoints, timing, sizes, and which sender deposits to which mailbox address,
  but never content. A 1:1 message to a current peer is sealed, so the relay
  sees its recipient but not its sender or chat (ADR 0016). Padding and Tor
  routing are planned, not implemented. Local transports avoid relay
  metadata. Relay transports reach people who are far away. The relay also
  sees each item's delivery class, so it can guess which entries are receipts,
  edits, deletes, or typing (§5.10).
- **Link previews reach the linked site.** The sender's phone loads the page
  once, so the site sees the sender's IP address. The app refuses IP literals
  and local names but does not resolve names first, so a public name that
  points at a private address is still fetched (§5.11).
- **Edit and delete windows use the receiver's clock.** A changed clock on the
  receiving phone moves its own window. It never lets anyone change another
  person's message (§5.10).
- **Endpoint trust.** A compromised or unlocked device defeats every guarantee.
- **No audit.** See below.
- **The MLS integration isn't audited.** OpenMLS supplies the protocol
  machinery. Pigeon's identity binding, policy extension, coordinator protocol,
  transactional storage, and host event reduction are project code. They need
  independent review and adversarial interoperability testing.
- **Key zeroization is limited at the FFI boundary.** OpenMLS and `ml-dsa`
  zeroize their own secrets. The core checkpoint holds MLS epoch secrets,
  KeyPackage private keys, and invite inbox seeds. It crosses the UniFFI
  boundary as plain bytes before the app seals it at rest, and nothing
  explicitly wipes those temporary copies (§5.6).
- **Two classical exceptions.** APNs provider tokens are ES256, and relay TLS is
  the hybrid `X25519MLKEM768`. Neither carries message content
  ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).

---

## Audit readiness (pre-audit notes)

**Pigeon hasn't had an independent security audit.** Treat no "secure" or
"private" claim as verified until it has. This section lists what an auditor
should examine and what must be fixed first. It is the to-do list for reaching
audit readiness.

### Audit scope (post-quantum release)

These items are new or unusual, and none has had outside review.

1. **RustCrypto `ml-dsa` 0.1.1 isn't audited.** It signs and verifies every
   ML-DSA-65 signature in `pigeon-core`, and so in `pigeon-client` and the
   terminal client. It also does so in the relay and in OpenMLS. For now, the
   evidence is a test, `PigeonMLDSAInteropTests`, in which CryptoKit `MLDSA65`
   and `ml-dsa` verify each other's signatures. The NIST ACVP vectors haven't
   been run yet. No production-ready claim can be made until `ml-dsa` is
   audited.
2. **Provisional MLS code points.** Suite `0x0051`
   (`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`) comes from
   `draft-ietf-mls-pq-ciphersuites`. Pigeon turns it on through the OpenMLS
   feature of the same name and pins every OpenMLS crate exactly. If the final
   RFC uses a different value, that is another clean break.
3. **Hand-rolled OpenMLS storage codec.**
   `pigeon-core/src/storage/openmls_codec.rs` converts OpenMLS's JSON values
   into a compact binary form
   ([ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md)).
   Check that it loses nothing, that its encoded length depends only on shape
   and not on secret bytes, and that malformed input fails closed.
4. **Hand-rolled WebSocket upgrade in the relay.**
   `pigeon-relay/src/socket/handshake.rs` and `LimitedRead` in
   `pigeon-relay/src/socket/inbound.rs` replace axum's upgrade, so a group
   socket accepts only small frames until it authenticates. Check the handshake
   checks and the frame limits before and after authentication.
5. **Welcome drops**
   ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
   Anyone who holds a 256-bit locator can fetch a drop before joining. Check
   these points:
   - the locator notice, which is a SHA-256 under `pigeon/welcome-drop/v1`
     and is sealed to an invite joiner's reply inbox
   - the relay's bounds on size, count, reads, and expiry
   - that a swapped or changed drop only stops the join
6. **1:1 chats as two-member MLS groups**
   ([ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md)). Check
   the member-id check on KeyPackages and Welcomes, the crossing-KeyPackage
   rule, and replay of KeyPackages and Welcomes against the issue time kept for
   each peer.
7. **Identity upgrade and move.** The classical-identity notice must delete
   nothing before an explicit confirmation and owner authentication. It must
   never read an Ed25519 seed as an ML-DSA-65 seed. The phone-to-phone move
   runs an ML-KEM-768 handshake with HKDF-SHA256 and AES-GCM frames.

Items 5, 6, and 7, card updates, relay mailbox ownership, invite links, group
relay capabilities, registration, coordinator receipts, recovery,
attachments, and edits and receipts have ProVerif models in
[`formal/`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md).
Check that each model matches the code it names. Check that its assumptions
hold: ideal primitives, an abstracted MLS, and the restrictions each model
states. The models leave out compromise, privacy, and group policy.

### Should address

8. **Skipped-key DoS bound.** A receiver keeps keys for up to 64 earlier
   messages from each sender and refuses a message more than 1,000 ahead.
   Review the memory cost under gaps an attacker chooses, including at 128
   members.
9. **Key lifetime and zeroization.** ⚠️ **Partly addressed** (§5.6). OpenMLS
   and `ml-dsa` zeroize their own secret material. Still open on the Pigeon
   side. The core checkpoint crosses the FFI boundary as plain bytes before it
   is sealed at rest. Those temporary copies still need to be kept few and
   wiped.
10. **Constant-time comparisons.** ⚠️ **Partly addressed** (§5.6). AEAD tag
    checks and signature verification run inside OpenMLS, `ml-dsa`, and
    CryptoKit. The member-id check compares public values and is an ordinary
    comparison, as §5.6 documents.
11. **Logging discipline.** Make sure no key material, plaintext, or
    safety-relevant state reaches logs, crash reports, previews, or test
    output.
12. **Keychain access control.** Consider gating identity-key use on biometrics
    or the passcode (`SecAccessControl`).
13. **At-rest storage.** Review encryption key derivation, what ephemeral chats
    guarantee, and secure deletion.

### Metadata and traffic analysis (design level)

14. **Padding and cover traffic** to reduce size and timing analysis.
15. **Advertisement and identifier rotation** to limit device tracking over BLE.
16. **Relay metadata minimization.** Uniform padding and optional Tor
    routing to hide client IP addresses. Sealed sender for 1:1 messages is
    done (ADR 0016); group messages still name their capability to the group
    relay. A first-contact KeyPackage carries the sender's root
    key in the clear to the recipient's mailbox (§5.7).

### Relay transport (on by default, users can turn it off)

17. **The relay stays zero-knowledge.** Verify that the relay only ever handles
    opaque ciphertext addressed by a digest of the recipient's key. It must have
    no field it can use to read, link, or tamper with content, beyond dropping,
    delaying, or replaying it.
18. **Replay and freshness across the relay.** Store-and-forward over a relay
    must not make KeyPackages, Welcomes, or messages easier to replay. This ties
    to item 6.
19. **Relay abuse and retention.** ⚠️ **Partly addressed.** Storage is bounded
    in each of these ways:
    - the size of each envelope and the queue depth of each mailbox
    - the mailbox count (`PIGEON_RELAY_MAX_MAILBOXES`)
    - byte quotas for each mailbox, group, and commit log, and a relay-wide
      ceiling on each kind of storage. A full budget refuses the new item and
      never drops one it accepted, and a restart with lower limits deletes
      nothing
    - an allowance for each source address (an IPv6 /64) in the second half of
      every budget, so one source cannot use up what is left for the others
    - age expiry
    - an outbound byte budget for each socket, and one for the relay
      (`PIGEON_RELAY_MAX_OUTBOUND_BYTES`) of which a client IP may hold a
      quarter. A client that stops reading stops being served, and its mail
      waits in the store
    - an idle limit on mailbox readers, and a limit on how long any client may
      take no bytes
    - a relay-wide inbound byte budget for authenticated group sockets
      (`PIGEON_RELAY_MAX_INBOUND_BYTES`)
    - caps on registered push tokens, for each mailbox and in total
    - blob quotas for each mailbox or group and in total, with at most 4,096
      blobs per scope, and a full relay refuses rather than evicts
    - 20 live items per connection every 10 seconds

    Still open. Deposits need no authentication by design, so an attacker with
    many source addresses can fill a mailbox or a budget, and new mail waits
    with its senders until the owner drains it or the entries expire. The
    server keeps no plaintext, no keys, and no logs that link people.
20. **Transport authenticity.** A malicious relay must not be able to forge
    "delivered" state, or inject packets that get past mesh dedup and
    authentication.

### What an auditor should focus on

- The audit scope items above, first.
- How Pigeon uses OpenMLS: the `pigeon-core` client API and transactions, the
  protobuf wire encoding and decoding, and the UniFFI bridge. MLS itself doesn't
  need a new audit.
- Domain separation of the values Pigeon derives itself: the member id, the
  root binding signature, the mailbox address and challenge, the safety number,
  and the Welcome drop hash.
- The member-id binding and how the app shows trust.
- That every field that affects decryption, trust, routing, or replay is
  authenticated.

---

## Contributor review checklist

- Are all fields that affect decryption, trust, routing, or replay
  authenticated?
- Is every derived key domain-separated by protocol context?
- Is any private material logged, serialized, previewed, or emitted in tests?
- Does the change keep identity continuous and keep resets explicit?
- Are replay, out-of-order, and dropped-message paths tested?
- Does the UI avoid implying a peer is verified before a safety-number
  comparison?
- Does transport and mesh code treat all Bluetooth metadata as public?
- Does new cryptography use an audited library instead of implementing
  primitives?
- Does the change keep every asymmetric primitive post-quantum?
  `scripts/check.sh` refuses classical crates and CryptoKit key types, but not a
  classical algorithm reached another way.
