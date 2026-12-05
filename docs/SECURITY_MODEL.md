# Pigeon — Security Model

> **Status: pre-release prototype. NOT independently audited.**
> This document describes the design and current implementation of Pigeon's
> security. It is a working model for implementation and review, **not** an
> audit report, and Pigeon should not yet be relied on against a real
> adversary. See [Audit Readiness](SECURITY_REVIEW.md#audit-readiness-pre-audit-notes).

Pigeon is a source-available messenger with open-source protocol, mesh, and relay
packages, built for **extreme privacy and security**
across offline-capable local transports and federated server transports.
In-range, messages can travel end-to-end encrypted over a local **Bluetooth Low
Energy mesh**. For peers who are **out of local range and on different
networks** (e.g. cellular), Pigeon can deliver the same end-to-end ciphertext
over the internet through a **zero-knowledge relay** — a self-hostable mailbox
that stores and forwards ciphertext addressed by a digest of the recipient's
public key and **never sees plaintext**.

Local mesh and federated relay delivery are transport options, not different
trust models. Relays learn connection metadata (endpoints, timing,
who-exchanges-with-whom) but no content, and they are never trusted for
confidentiality, authentication, or integrity. Identity is a key pair on your
device; there is nothing to register with a central Pigeon service.

---

## 1. Goals

- **Confidentiality** of message contents from relay devices and passive radio
  observers.
- **End-to-end encryption** between conversation participants; intermediate mesh
  relays forward ciphertext they cannot read.
- **Mutual authentication** of peers via long-term identity keys.
- **Human-verifiable trust**: a safety number users compare out of band to
  detect impersonation / man-in-the-middle.
- **Forward secrecy** (a compromised key does not expose past messages) and
  **post-compromise security** (the channel heals after a compromise) at the
  conversation layer. A group heals as commits update its members' leaves. A 1:1 chat does not
  commit after it opens, so it heals only when it is replaced (§5.3).
- **Transport flexibility without weakening trust.** Local and relay transports
  carry the same end-to-end-protected bytes. Relays are blind ciphertext
  mailboxes and are never trusted for confidentiality, authentication, or
  integrity, all of which are enforced end-to-end below the transport.
- **Auditability**: Pigeon's own security-critical code is small and
  readable. It implements no primitive and no protocol machinery; those come
  from OpenMLS, RustCrypto, and CryptoKit.

Pigeon's own protocol steps on top of MLS have symbolic models in
[`formal/`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md): first contact and card updates (§5.7), relay mailbox
ownership (§6.1), Welcome drops (§5.8), and group relay capabilities across a
replacement (§5.8). ProVerif proves their authentication, secrecy, and replay
properties against an attacker who controls the network and every relay (for
group capabilities, the network and a removed member), assuming ML-KEM-768 and
ML-DSA-65 are secure. The models do not cover MLS, the primitives, or the
Rust and Swift code. `scripts/verify-protocols.sh` runs them.

## 2. Non-Goals (current prototype)

- Production-grade security guarantees (pending external audit).
- Anonymity against an adversary observing local Bluetooth radio.
- Strong metadata privacy (who talks to whom, when, message sizes/timing).
- Protection from a compromised or unlocked endpoint device.
- Multi-device identity sync.

---

## 3. Architecture Overview

> **Visual walkthrough.** For an illustrated, plain-language version of the flows
> below — identity exchange, opening a chat, message keys, and each transport —
> see [How Pigeon Works](HOW_IT_WORKS.md). Its accessible SVG flow diagrams show
> what each party's keys do and what a relay can and cannot see.

```
┌──────────────────────────────────────────────┐
│ App (SwiftUI, iOS target; iPad-on-Mac capable) │
│  onboarding · contacts/QR verify · chat        │
├──────────────────────────────────────────────┤
│ Storage  encrypted-at-rest + ephemeral mode     │
├──────────────────────────────────────────────┤
│ Mesh  packet format · TTL · dedup ·             │
│                 store-and-forward relay          │
├──────────────────────────────────────────────┤
│ Transport (`Transport` protocol)  pluggable pipes│
│   • BLE: CoreBluetooth central+peripheral · GATT │
│   • Local Wi-Fi: Multipeer, encrypted session    │
│   • Relay (default on): blind ciphertext mailbox │
│   moves opaque ciphertext only · runs concurrently│
├──────────────────────────────────────────────┤
│ pigeon-core (Rust, via PigeonFFI XCFramework)    │
│   MLS suite 0x0051 (OpenMLS) for 1:1 and group   │
│   chats · root binding in every leaf             │
├──────────────────────────────────────────────┤
│ Identity (app)  ML-DSA-65 root seed in Keychain, │
│                 member id, safety number         │
└──────────────────────────────────────────────┘
```

End-to-end encryption is performed by the conversation endpoints (the MLS
groups in `pigeon-core`). The mesh layer relays opaque ciphertext;
**relays learn routing/metadata but never plaintext.**

---

## 4. Identity & Trust

- Each device generates a long-term **ML-DSA-65** root identity key on first
  launch (CryptoKit `MLDSA65`, from a random 32-byte seed).
- The seed is stored in the **Keychain**, always `…ThisDeviceOnly`:
  device-only, excluded from iCloud and backups. It is always
  `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (see below).
- **Background delivery (always on).** To notify the user of new messages while
  the device is locked, a background relaunch must read the ML-DSA-65 root seed
  to authenticate to the relay, so the seed is readable while locked after the
  first unlock since boot. There is no setting to turn this off
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)); an install that
  had turned it off in an earlier build is rewritten to this class on its next
  unlocked launch. The trade-off is a wider window for forensic extraction of
  the root seed from a powered-on, already-unlocked device. The ADR lists what
  that seed gives an attacker and what it does not. The message itself is never decrypted while locked. A cold
  background launch holds inbound envelopes in memory and leaves them on the
  relay, unacked. The notification service extension (run on each content-free
  push) reads the same root seed from a shared `…ThisDeviceOnly` Keychain
  access group, signs the relay's challenge with CryptoKit `MLDSA65`, and moves
  envelopes into an app-group spool (`completeUntilFirstUserAuthentication`),
  fsyncing each before acking the relay. Spooled entries are the relay's opaque ciphertext; their
  only new at-rest exposure is the sender and recipient mailbox addresses in the
  session-envelope header, which the relay already sees. The extension never
  decrypts or touches core or MLS state; the app drains the spool through the live
  inbound path after the vault is unlocked and deletes an entry only once the
  core has durably consumed it. Plaintext and history stay behind the
  biometric-gated vault. Locked startup is
  load-existing-only: it can never generate or replace an identity before
  protected data becomes available.
- MLS signing, group-capability, and group-recovery private keys always use
  `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`. They are migrated to that
  class when loaded. A process that loaded them before screen lock may retain
  them in memory for durable running-process delivery; a cold locked launch
  cannot load them or mutate group cryptographic state.
- **Secure Enclave is deliberately not used**: the root seed must reach the
  Rust core, the notification service extension, and a phone-to-phone move,
  and a Secure Enclave key cannot leave the enclave.
- The root key's **member id** (SHA-384, below) names the device's identity. Its
  relay **mailbox address** is a SHA-256 digest of the key (§6.1).
- Public identities are exchanged **in person via QR code** or remotely as a
  `https://pigeonwire.app/contact` link containing the same public ContactCard. A remotely
  imported card is explicitly marked **not verified in person**. The card is
  version 4: the owner's 48-byte **member id** (SHA-384 of
  `"pigeon.mls.member-id.v1"` and the ML-DSA-65 root key), their 32-byte relay
  mailbox address, a name of up to 64 bytes, and up to four relay URLs, at most
  600 bytes. It is unsigned (§5.7). A version 1 to 3 card is refused with
  `Error::LegacyContactCard`.
- An app that embeds `pigeon-client` and has its own accounts can add a
  contact from a card its **key directory** returns for an account. That
  contact is marked **vouched by** the directory, not verified in person: the
  directory's operator could return their own card. A directory that later
  returns a different key for the account adds a separate contact and a
  `DirectoryKeyChanged` event; it never replaces the old contact. Comparing
  safety numbers upgrades a vouched contact to verified in person
  ([ADR 0008](adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).
- From the two member ids the core derives a **60-digit safety number**. Each
  side's 30 digits come from its member id, iterated 5,200 times through
  SHA-512 under `pigeon.safety-number.v2`, and the halves are ordered by member
  id, so both phones show the same number. Users compare it over a trusted
  channel to detect MITM. Bumping that context version changes every safety
  number, so contacts must re-compare in person.
- **Identity reset** generates a fresh key, irreversibly invalidating all
  existing trust relationships. This is, and must remain, user-visible.
- **Upgrade from a classical identity.** An install from before post-quantum
  Pigeon holds an Ed25519 root. It starts at a full-screen notice and builds no
  services, so nothing is sent with classical keys. The notice says what is
  erased (contacts, chats, history, groups, display name), what is kept (relay
  list, app settings), and that contacts must add each other again and
  recompare safety numbers. Only an explicit confirmation and device-owner
  authentication (skipped on a device with no passcode) run the reset, which also deletes the Ed25519 seeds. Old keys
  are never reinterpreted as new ones.
- A reinstall that loses the app container but retains the Keychain identity
  stops at a recovery screen. Starting fresh requires device-owner
  authentication, erases the old store family and scoped keys, and rotates both
  the root identity and vault key. A checkpoint continuity marker also prevents
  an existing installation from silently recreating missing core state.
- A phone-to-phone move requires the unlocked old phone and fresh owner
  authentication. Both phones compare a 12-digit code derived from an ephemeral
  ML-KEM-768 key exchange (CryptoKit `MLKEM768`): the old phone sends a
  1,184-byte encapsulation key and the new phone returns a 1,088-byte
  ciphertext. A 65-byte P-256 hello from an older build is refused with an
  "update both phones" message. Directional AES-GCM frames carry the root seed, scoped
  signing seeds, the live core checkpoint, contacts, and group metadata over
  nearby transport. Saved direct and group message history is excluded. The
  receiving phone stages identity seeds in ThisDeviceOnly Keychain slots and
  the checkpoint under a random staged vault key. It activates only after
  recording a root-signed retirement receipt sent after the old phone's
  Clean Slate completes. An unretired staged move can be discarded only after
  an explicit warning and device-owner authentication. An offline, lost old
  phone cannot authorize recovery of that identity. If the old phone relaunches
  with a prepared move record, its session remains frozen before any core
  transaction or link resubscription; a corrupt record blocks restore. The
  record is removed before the old session may resume after cancellation.

> **Identity ↔ chat binding:** a 1:1 chat is a two-member MLS group. Each side
> accepts the other's MLS leaf only if the leaf's root key hashes to the member
> id it holds for that contact. The safety number is derived from those member
> ids, so comparing it authenticates the encrypted chat (§5.2). (Still in scope
> for the overall audit.) See
> [Audit Readiness](SECURITY_REVIEW.md#audit-readiness-pre-audit-notes).

---

## 5. Cryptographic Design

Every chat, 1:1 or group, is an **MLS 1.0 (RFC 9420)** group run by OpenMLS
inside `pigeon-core` on suite `0x0051`
(`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`). A 1:1 chat is a group of exactly
two members. Pigeon does **not** implement the key schedule, the secret tree, or
any primitive. It adds the root binding in each leaf (§5.2) and the rules for
opening and replacing a 1:1 chat (§5.7). App-side at-rest storage uses Apple
**CryptoKit**. The decision and its alternatives are in
[ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md).

### 5.1 Primitives
Suite `0x0051`, as used by OpenMLS:
- **ML-KEM-768** (FIPS 203) for HPKE: Welcome secrets, commit path secrets, and
  invite mailboxes.
- **ML-DSA-65** (FIPS 204) for KeyPackage, leaf, commit, and root signatures.
- **HKDF-SHA384** for the MLS key schedule and HPKE.
- **AES-256-GCM** for message encryption.

Pigeon's own hashes:
- **SHA-384** for the member id (§5.2).
- **SHA-256** for relay mailbox addresses (§6.1).
- **SHA-512** for the safety number (§4).

App-side, via CryptoKit:
- **ML-DSA-65** (`MLDSA65`) for the root key, relay mailbox auth, group relay
  capabilities, and retirement receipts.
- **ML-KEM-768** (`MLKEM768`) with HKDF-SHA256 for the phone-to-phone move.
- **AES-256-GCM** for at-rest storage (`SecretBox`) and move frames.
- **SHA-256** for checkpoint and move-archive integrity digests.

The relay mailbox address (SHA-256) and the member id (SHA-384) are computed
in `pigeon-core` and reach the app through the FFI.

Every asymmetric primitive Pigeon controls is ML-KEM-768 or ML-DSA-65, with no
classical component ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).
Two classical exceptions sit outside Pigeon's control, and neither carries
message content:
- **APNs provider tokens** are ES256 (P-256) JWTs, because Apple requires it.
  Only the official relay's push gateway signs them.
- **TLS to relays** uses the hybrid `X25519MLKEM768` group, because client TLS
  stacks offer no ML-KEM-only group. The terminal client offers only that group;
  the app uses the system TLS stack. Message confidentiality never depends on
  TLS.

`deny.toml` refuses a direct dependency on a classical asymmetric crate, and
`scripts/check-swift-classical-crypto.sh` refuses CryptoKit `Curve25519` and
`P256` in Swift. Both run in `scripts/check.sh` and CI.

### 5.2 Identity binding
A contact is named by its **member id**: SHA-384 of `"pigeon.mls.member-id.v1"`
and the member's 1,952-byte ML-DSA-65 root key, 48 bytes. Each MLS leaf carries
extension `0xf002`, which holds the root key and the root's signature over the
leaf signature key. In a 1:1 chat the extension also names the member id of the
one peer the leaf was issued for, and the issuer's clock in milliseconds. The
leaf signs the extension.

A client accepts a peer's leaf only if its root key hashes to the member id the
client holds for that contact, and only if the leaf names this client as its
peer. The safety number is derived from the two member ids (§4), so comparing it
authenticates the chat. Group leaves use the same binding; see
[ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).

### 5.3 1:1 chats
- A 1:1 chat is one OpenMLS group with two leaves. The card owner creates it
  with one Add commit and sends the other side the Welcome. Neither side
  commits after that, so the chat stays in its first epoch.
- Each message key comes from the MLS secret tree and is deleted after use, so
  a later compromise does not expose earlier messages. A receiver keeps keys for
  up to 64 earlier messages per sender, for out-of-order delivery over mesh and
  relay, and refuses a message more than 1,000 ahead. A message whose key was
  already used fails to decrypt, so a replayed message is refused.
- **No post-compromise healing inside a chat.** The chat never commits after
  it is created, so an attacker who copies a device's chat state can read later
  messages in that chat until the chat is replaced (§5.7).
- The sender of a chat message is inside the encryption. The envelope names only
  the group id in the clear.

### 5.4 Wire format
All cards, envelopes, and payloads use the shared **`pigeon.wire.v1`** Protocol
Buffer schemas under `proto/pigeon/wire/v1/`, encoded identically by the Rust
core and the Swift app. A 1:1 chat crosses the wire as
`pigeon.wire.v1.PairwiseEnvelope`, which carries one of:
- a `PairwiseKeyPackage`: a TLS-encoded KeyPackage and the sender's relay URLs,
  which are unauthenticated routing hints;
- a Welcome, as a TLS-encoded `MLSMessage`;
- a chat message, as a TLS-encoded `MLSMessage` holding a `PrivateMessage`.

The plaintext of a chat message is `PairwisePayload`. On the first message of a
message request it also carries the sender's card. Measured sizes: card 132 B,
KeyPackage envelope 16,400 B, Welcome 28,501 B, first message 3,572 B, and a
later message 3,450 B.

### 5.5 Why MLS for 1:1 chats
- **One protocol, post-quantum.** Every asymmetric primitive Pigeon controls is
  post-quantum ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).
  Running 1:1 chats on the same MLS suite as groups means one protocol, one
  binding, and one set of checks to review.
- **Cross-platform core.** A Rust core can back future non-Apple clients without
  re-implementing the protocol per platform.
- **Cost.** First contact needs the card owner online once, for one round trip
  (§5.7), and a message is about 3.4 KB.
- **License:** the reusable messaging-core, mesh, and relay packages should
  remain open and copyleft, not source-visible-but-closable.
  **`pigeon-core`, `pigeon-ffi`, `pigeon-mesh`, `pigeon-client`, the protobuf
  schema under `proto/`, and the `formal/` models are MPL-2.0**, so closed apps
  can embed them while modified Pigeon files stay open. **`pigeon-relay`,
  `pigeon-cli`, and the test-only `pigeon-e2e` are AGPL-3.0-only**, so a
  modified relay offered over a network must keep its source available
  ([ADR 0007](adr/0007-the-sdk-path-is-mpl-2-0.md)). The iOS app and app-specific code
  are source-available for transparency, local development, and security review,
  but are not open source; commercial use, redistribution as an app, and
  App Store/TestFlight publication require permission from the Pigeon
  maintainers.

### 5.6 Constant-time comparisons & key handling

Secret comparisons happen inside vetted code. AEAD tag checks and the key
schedule live in OpenMLS and its RustCrypto provider. ML-DSA-65 verification
runs in the `ml-dsa` crate (Rust core) and CryptoKit (app). The one
authentication decision Pigeon makes in its own code is that a leaf's root key
hashes to the expected member id and that the leaf names this client. Both are
**public** values, so the check is defense in depth rather than a
confidentiality-critical secret comparison.

MLS secret state (epoch secrets, message keys, and KeyPackage private keys)
lives in the OpenMLS storage inside the sealed core checkpoint. OpenMLS deletes
a KeyPackage's private key when its Welcome is joined, and the core deletes a
chat's group and keys when the chat is replaced or the contact removed. Pigeon's
own secret handling is limited to the root identity seed (Keychain) and the
sealed core checkpoint (vault).

### 5.7 First contact — KeyPackage and Welcome

Alice scans Bob's card. The card cannot carry a KeyPackage or the 1,952-byte root
key, so the chat takes one round trip:

1. Alice's core issues a KeyPackage whose leaf names Bob's member id as its only
   peer. It sends the KeyPackage to Bob's mailbox address over the relay or the
   mesh, with her relay URLs. Anything Alice writes before the Welcome waits in
   her checkpoint.
2. Bob's core checks that the leaf names him, creates the two-member group, and
   replies with the Welcome to Alice's mailbox.
3. If Alice is not Bob's contact, she becomes an incoming message request. At
   most 50 requests are held. Bob's device still answers with the Welcome. Her
   first message must carry her card inside the encryption, and Bob's core
   checks that the card names the authenticated sender.
4. Alice accepts the Welcome only for her outstanding KeyPackage, only if Bob's
   leaf root key hashes to the member id she scanned, and only if his leaf names
   her as peer. Her queued messages then go out.

If both sides send a KeyPackage and neither has a chat, the side with the lower
member id creates the chat. The other side sends its outstanding KeyPackage
again, or a fresh one if it has expired, and waits for the Welcome. The copy
opens the chat when the first never arrived, for instance because the lower
side had blocked the sender then and dropped it. A lower side that already
created the chat from the first copy ignores the second as already consumed,
and the issue-time floor refuses it if its bytes differ. A blocked
member's KeyPackage is not recorded as consumed, so the same KeyPackage counts
once that member is unblocked.

**Attacker model.**
- **The relay learns who starts a chat with whom.** A KeyPackage holds the
  sender's root key and travels with the sender's relay URLs, both in the clear,
  to the recipient's mailbox address. A relay or mesh forwarder can link that
  root key to that mailbox. Welcomes and chat messages name only a group id.
- **The card is unsigned.** A signature would be 3,309 bytes and checkable only
  with the root key, which the card cannot hold. The member id is the
  commitment. Changing a card's mailbox address or relay URLs only stops the
  chat from opening, because Alice accepts only a Welcome whose creator hashes to
  the scanned member id. Changing the member id makes it a different person's
  card, the same as handing Alice someone else's card, and the safety number
  shows it.
- **A stranger learns that a device is online.** Bob's device answers any
  KeyPackage that names him with a 28 KB Welcome, up to the 50-request cap.

**Replay and replacement.**
- Each contact records the newest issue time seen from the peer, from their
  KeyPackage or their leaf in the chat. A KeyPackage opens or replaces a chat
  only if its issue time is strictly newer. On replacement, the old group and
  its keys are deleted.
- Removing a contact keeps that issue time in a list of the last 1,024 removed
  peers. A replayed KeyPackage therefore never replaces a live chat and never
  reopens a chat removed within the last 1,024 removals.
- A Welcome is accepted only for this client's outstanding KeyPackage, whose
  private key OpenMLS deletes on joining. A replayed Welcome is refused, and so
  is a crossing KeyPackage that arrives after its Welcome.
- Removing and re-adding a contact on either side, or losing local state, sends
  a fresh KeyPackage, and the other side replaces the chat on its own. Messages
  sent on the old chat in the meantime are lost.
- **Clock caveat.** Replacement needs the peer's clock to move forward. If a
  device's clock moves back, a re-add from that device is refused until its
  clock passes the recorded time. That costs availability, not confidentiality
  or authenticity.

**Card updates.** When a user changes relays, the app or `pigeon-client` sends
the new version 4 card inside each open chat as a `DirectContactCardUpdate`,
with the sender's clock in milliseconds. MLS authenticates the sender. Each
side refuses an update whose card names any member id but the chat's peer: the
sender's core refuses to send one, and the receiver's core refuses to apply
one. The receiver takes only the relay URLs, keeps the contact's name,
verification, and relationship, and ignores an update no newer than the last
one it applied. A message request does not apply a card update.
The [first-contact model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
proves that an accepted update names the chat's peer; it does not cover the
relay URLs an update installs.

### 5.8 Group chats — MLS

Group chats use **MLS 1.0 (RFC 9420)** through OpenMLS 0.9 in `pigeon-core`, with
ciphersuite `0x0051` (`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`); a KeyPackage,
Welcome, or group on any other suite is refused. Each member's MLS leaf
signature key is a separate ML-DSA-65 key. The leaf's credential is the member
id, SHA-384 of `"pigeon.mls.member-id.v1"` and the member's root key; the leaf
extension `0xf002` carries the root key, the root's domain-separated signature
over the leaf signature key, and the member's group capability and recovery
keys. The group context names members by id, and every client rebuilds and
checks the full policy against the tree it holds. See
[ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md). The
OpenMLS signer delegates back to the platform identity boundary; private
identity and MLS state do not cross into Swift or `pigeon-ffi`.

The core persists the OpenMLS storage checkpoint, authenticated group policy,
pending mutation, replay ledgers, application events, and outbound effects as one
transaction. Ciphertext or host-visible events are not released before that
checkpoint commits. The app then persists replayable events in its encrypted
history before acknowledging them to the core. This ordering prevents a crash
from reusing an MLS state or losing the sender's local message projection.

Membership is mutable and capped at 128. An owner can create a group alone and
add members later. One policy-checked commit adds a batch of members with one
Welcome; the policy checks each member and accepts or refuses the batch whole.
The committing admin's core deposits that Welcome once on the group relay as
a Welcome drop under a random 256-bit locator
([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
Only after the relay confirms the deposit does it send each new member a small
locator notice: the locator, the group relay URL, and the SHA-256 of the
Welcome under `pigeon/welcome-drop/v1`. A contact gets it inside the 1:1 chat;
an invite joiner gets it sealed to its reply inbox and signed by the invite
mailbox key. The member fetches the drop by locator before it is a member and
joins only if the bytes hash to the notice; a relay that alters or swaps the
Welcome can only stop the join. The creation commit adds the largest batch
whose commit, the Welcome drop, and other effects fit the 16 MiB
pending-effect budget; a 128-member group fits in one commit. If another
admin's commit takes the epoch first, the batch goes back to the front of the
queue and is added in a later commit. Invitees left over when the budget is
short are added in further batches once the host has acknowledged the previous
batch's effects; they and their already verified join material are kept in the
owner's sealed checkpoint and shown in the group snapshot. An invitee whose
join material fails a check is dropped before its batch is staged and reported
to the owner with a `GroupInviteeNotAdded` event. The
immutable
owner identity is always an admin and cannot be removed or demoted. Authenticated
policy commits enforce admin membership changes, owner-only name/relay/mesh
changes, member leave, and owner dissolve. Dissolution is terminal: after the
dissolution commit is appended, the owner revokes the group at the relay, which
immediately refuses further appends, coordinator submissions, and capability
changes but keeps read access and the signed coordinator log for one group TTL
so offline members can still receive the terminal commit. Each roster mutation advances the MLS
epoch: joiners receive no pre-join message keys, and former members receive no
post-removal epoch keys.

Each group selects one relay deployment. Its group endpoint provides both the
opaque ciphertext mailbox and a coordinator that serializes concurrent MLS
commits. Coordinator receipts are ML-DSA-65-signed and bound into the group policy.
The coordinator is untrusted for confidentiality and authorization: clients
validate receipts, MLS commits, and policy transitions. A malicious coordinator
can delay, drop, replay, or withhold progress, but should not be able to forge a
valid transition or decrypt content. Control messages inside the members' 1:1
chats carry join requests, join material, and Welcome locator notices before a new member can authenticate to
the group mailbox. A member's leave travels in the group instead: its MLS
self-remove proposal, signed by its leaf and encrypted to the group's epoch, is
a group mailbox entry, so any online admin can commit the leave without owner
availability and without a 1:1 chat with the leaver. The departing member is
the proposal's authenticated MLS sender, never a field the entry claims. The
relay sees from the clear MLS header that the entry is a proposal rather than an
application message. The core rejects signed addressed controls received
outside their authenticated pairwise wrapper. It refuses a command that would
address a control to someone with no 1:1 chat, and issues join material only to
the contact that signed the request. Normal group messages are encrypted once
with MLS, not fanned out.

Clients persist a coordinator receipt sequence independently from the group
message cursor. A wake drains both bounded streams until empty. A correctly
signed receipt whose opaque candidate fails MLS or policy validation is consumed
transactionally and emits a security-warning event; this prevents a malformed
entry from wedging every later sequence without treating it as valid group state.

Group delivery uses the selected relay. The app does not send or accept group
messages over the local mesh; pairwise chats can still use local transports.

Group delivery receipts are MLS application messages, so only members can read
which messages they acknowledge. A member queues receipts durably and sends them
as one batched acknowledgement per group after an interval that grows with group
size (2 seconds, or half a second per member, whichever is longer), or as soon
as 128 are queued. The relay sees each batch as one more opaque group entry from
that member's capability; batching limits both mailbox growth and how precisely
the relay can time when each member read the group.

Every roster entry authenticates that member's Pigeon root identity, MLS
signature key, relay-capability key, and recovery key in the MLS group-context
policy. Membership commits replace the relay's complete capability set rather
than editing individual grants. Only the admin whose commit the coordinator
ordered sends that replacement; every other member, admins included, waits to
authenticate with its new capability. The app does not surface the membership event
until the selected relay confirms that canonical replacement, so a removed
member's old read/append capability is revoked before the removal is presented
as complete. A replaced capability can still authenticate, for one group TTL
or 16 later replacements, whichever ends first, but only to read the
coordinator log: a member that was offline needs the commit there to learn its
new capability id. The commits are MLS ciphertext under each epoch's keys, so a
removed member can read only the commit that removed it; it can see the count,
size, and timing of later commits until those bounds end
([ADR 0009](adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md)).

If the selected coordinator is unavailable, any current admin may propose a
replacement relay/coordinator binding. The proposal commits to the exact group,
MLS epoch, policy revision and hash, roster hash, last coordinator receipt, and
the replacement capability-set hash. When delegated admins exist, a strict
majority of those non-owner admins must sign with their policy-bound recovery
keys; the permanent owner is the sole endorser only when no delegated admin
exists. Proposals and endorsements travel as application data inside the
existing MLS group over its current group mailbox. Recovery can proceed without
the owner while that relay remains reachable; a relay outage blocks proposal
delivery until connectivity returns. The result is an ordinary MLS epoch
transition, and stale, replayed, minority, or removed-member certificates fail
closed. Recovery restores coordination authority, not connectivity.

---

## 6. Transport & Mesh

The transport layer is a pluggable `Transport` abstraction: a "dumb pipe" that
moves **opaque ciphertext** between peers and knows nothing about encryption,
identity, or routing. Encryption (§5) and the mesh sit above it, so every
transport carries the same end-to-end-protected bytes and any number can run at
once.

- **BLE transport:** CoreBluetooth, each device acting as both central and
  peripheral; a custom GATT service; message chunking/reassembly to fit BLE MTUs;
  framing. Offline-capable local delivery with no server involved.
- **Local Wi-Fi transport:** Multipeer Connectivity with an encrypted session
  (`.required`) and a random per-launch peer name with no discovery info. Any
  nearby device can join, so the app drops a frame larger than one mesh message
  (256 KiB) and caps the bytes and frames each peer can have waiting.
- **Mesh:** packet format with TTL, duplicate-suppression (seen-cache), and
  **store-and-forward** relaying so messages hop toward out-of-range peers.
  Relays handle ciphertext only.
- **Opening a 1:1 chat takes one round trip.** The sender's KeyPackage and the
  card owner's Welcome can each travel over mesh or relay. Messages written
  before the Welcome arrives wait in the sender's checkpoint, so the card owner
  must be online once before the first message is delivered (see §5.7).

### 6.1 Relay transport (remote delivery) — on by default, user-controllable

![Federated relay flow](diagrams/pigeon_04_relay.svg)

Two devices that are out of Bluetooth/local-Wi-Fi range and on different networks
(e.g. both on cellular) **cannot connect directly**: behind NAT/CGNAT a phone can
dial out but cannot be dialed in, so there is no peer-to-peer path. Reaching them
requires a mutually-reachable rendezvous — a **server**. This is a property of
the internet, not a Pigeon limitation. Pigeon treats that rendezvous as an
untrusted federated transport, not as part of the security boundary.

Pigeon keeps the trust cost minimal:

- The relay is a **zero-knowledge mailbox**: clients connect *outbound* (e.g.
  WebSocket), upload ciphertext **addressed by a digest of the recipient's public
  key**, and the relay stores-and-forwards it. It is just another `Transport` carrying the same
  MLS ciphertext — **it cannot read messages**, and confidentiality,
  authentication, integrity, forward secrecy, and the safety-number trust check
  are all unchanged and enforced end-to-end below it.
- It is **on by default, user-controllable**, and **self-hostable** (run your own; a homelab/Kubernetes or
  small VPS deployment is sufficient). The design is **federated** — each user
  advertises the relay(s) they can be reached at in their ContactCard, and a
  sender deposits only on *that recipient's* relays. Independent relays, chosen
  per user, like email or Nostr relays — no single central party, no
  server-to-server protocol.
- **Relay URLs are unauthenticated delivery hints.** The card's relay list is
  unsigned (§5.7), and so is the list that travels with a KeyPackage. A wrong
  or malicious relay can observe that ciphertext for a mailbox exists, or drop
  it (a DoS), but it cannot read content or affect trust, which rest on the
  member id and MLS. Reading a mailbox still requires proving ownership of its
  key (a signed challenge), so a relay cannot hand your mailbox to anyone else.
  A client deposits each 1:1 item on every relay on the recipient's latest
  card. Until a chat opens, a card's mailbox address is only a claim, so a card
  that claims a mailbox an opened chat owns, or that another unopened card also
  claims, does not choose that mailbox's relays.
- **A dropped relay is read for a while.** After you remove a relay, your app
  or client keeps authenticating to it and reading your mailbox there until
  every contact has acknowledged your new card and the relay has nothing left,
  or for 30 days at most (the relay's default storage time). Until then that
  relay keeps seeing your connections. The notification extension reads it too,
  and moving your identity to a new phone carries the list, so the new phone
  reads it instead.
- **Mailbox addresses are key digests.** A pairwise or invite mailbox address is
  `SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`, 32 bytes, so
  relay and mesh addressing keep their size while keys grow to 1,952 bytes. To
  read a mailbox, a client answers the relay's random 32-byte nonce with the
  full public key and an ML-DSA-65 signature over
  `"pigeon/mailbox-challenge/v1" || nonce`. The domain string keeps a signature
  over relay-chosen bytes from passing as any other Pigeon signature. The relay
  checks that the key hashes to the address before it verifies the signature,
  in one function. The transcript does not name the relay, so a malicious relay
  could forward another relay's challenge and use the answer there to read (and
  acknowledge) that mailbox's ciphertext; content stays end-to-end encrypted.
  The [mailbox ownership model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md) reproduces this forwarding attack. A
  depositor needs only the address, so the relay learns a mailbox's public key
  only from its owner. Every relay check (mailbox ownership, group capability
  registration and challenge, coordinator receipts) is ML-DSA-65; a 32-byte
  Ed25519 key is rejected as malformed. A relay upgraded from the Ed25519 release
  deletes the state an Ed25519 key bound on first start and logs only counts.
- **What the relay can see is metadata**, not content: client IP/endpoints,
  timing, message sizes, and that *some* sender is delivering to mailbox address X.
  Mitigations (sealed-sender addressing, padding, and routing over **Tor** to hide
  IPs) are planned, not yet implemented.
- Pairwise envelopes are journaled to local SQLite before the relay replies
  `published` (senders retire their copy on that receipt) and deleted on
  acknowledgement, expiry, or eviction. Group authorization, ciphertext,
  cursors/tombstones, and signed coordinator receipt chains are committed to
  local SQLite before acknowledgement so a restart cannot forget a revocation or
  reuse a coordinator sequence. The durable database contains no
  plaintext or private client keys, but it does retain group-level metadata and
  opaque content until TTL/cursor reclamation. Startup fails closed if the
  configured coordinator signing key does not match the stored log identity.
- **New group registrations cost proof of work.** Anyone can register a group
  without an account, so a relay asks for a SHA-256 proof of work bound to the
  signed registration before it allocates a slot. This raises the cost of mass
  registration but does not stop a well-funded attacker; the active-group limit
  and operator monitoring still matter. An idle group's lease expires and frees
  its active slot, but the relay keeps its capabilities, authorization
  generation, cursors, and next sequence on disk. A stale admin therefore cannot
  re-register the group to reset them, and a current member can reactivate it.
  The retained state grows over time, so it needs a disk budget.
- **Invite inboxes hide who is joining.** A group invite link names a
  pseudonymous inbox key, not an admin's identity. The joiner encrypts its
  request with HPKE (ML-KEM-768, HKDF-SHA384, AES-256-GCM) to the inbox's
  ML-KEM-768 key, with its root-signed intent inside the ciphertext, so the
  relay sees neither party's root identity. Join material and the admin's reply
  are sealed the same way, each under its own HPKE info string, with the ticket
  digest as associated data. The relay stores the request durably until an
  admin acknowledges it and cannot approve a join. Invite inboxes never register push tokens, so the relay cannot link a public
  invite address to a device. Revocation and use limits are enforced by the
  issuing admin's app. A malicious current admin can already add anyone, so a
  link adds no protection against one; current members still verify every MLS
  Add and capability rotation.
- **Group Welcomes are dropped once on the group relay.** An admin deposits each
  add commit's Welcome on the group relay under a random 256-bit locator and
  sends each joiner only the locator, the relay URL, and the Welcome's hash
  ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
  The Welcome is encrypted to each joiner's KeyPackage, so the relay cannot
  read it. It learns which group deposited a drop, its size, the `readers`
  count, when it was deposited, and when and from which connection it was
  fetched. It already sees each new member connect to the group soon after, so
  this links nothing new. Fetching needs only the locator, not membership, so
  anyone who learns a locator can download that ciphertext; it is still
  useless without the joiner's KeyPackage keys, and the joiner checks the hash.
  Drops expire after `PIGEON_WELCOME_DROP_TTL_SECS` (7 days by default) or
  after three fetches per reader, whichever comes first. A malicious relay can
  drop or withhold a Welcome, which stops that join.
- **Relay compatibility is negotiated before mailbox access.** The app and relay
  exchange inclusive minimum/maximum relay-protocol versions before publish,
  subscribe, authentication, acknowledgement, or push registration. Both select
  the highest overlapping version. Missing, malformed, or disjoint ranges fail
  closed; an incompatible relay is excluded from delivery, reachability, and new
  contact cards, while remaining visible in settings for diagnosis. This version
  is independent of the app and relay SemVer. Relay 0.6.0 accepts only mailbox
  protocol 5 and group relay protocol 9. A malicious relay can lie about its
  range, so negotiation prevents accidental incompatibility but does not add
  trust or weaken end-to-end authentication.

> A relay is **untrusted infrastructure**. Compromising or operating one yields
> metadata and the ability to drop/delay/replay ciphertext (a denial-of-service
> and traffic-analysis position), but **never plaintext, impersonation, or a
> trusted session** — those are gated by the member-id check on each MLS leaf
> and by MLS message authentication, which the relay cannot forge.

#### Push wake-up (APNs) — official relay only, on by default

Relay delivery is otherwise WebSocket-pull only: to receive, the app must be
running and holding an authenticated subscription to its mailbox. iOS suspends or
terminates backgrounded apps, so a message can sit in the mailbox unseen until the
user reopens Pigeon. APNs is the only Apple-sanctioned way to wake a suspended or
terminated app, and an APNs push to the Pigeon bundle id can only be signed by the
holder of the app's `.p8` key — the app publisher. So push **cannot be federated**:
the **official** Pigeon relay additionally runs a thin APNs gateway; self-hosted
and third-party relays leave it unconfigured and never push (best-effort
background reception, exactly as before).

It is **on by default but user-controllable** (Relays → Push wake-ups turns it
off, falling back to best-effort background reception). When on, the app sends
its APNs device token to each relay it advertises, after the *existing*
mailbox-ownership handshake (`Subscribe → Challenge → Auth`), so a token can
only ever be bound to a mailbox by that mailbox's key holder — no new trust
path. A relay without a push gateway answers `push not supported` and keeps
nothing, but it has seen the token. The app sends no token to a dropped relay
it is only draining. When ciphertext is deposited for
a mailbox with a registered token, the gateway sends a **content-free** visible
alert ("New message / Open Pigeon to read your message") — no sender, content, or
count. The push runs the notification service extension, which spools the
mailbox's ciphertext (§4); the app decrypts it after unlock through the
unchanged locked-receive pipeline. **No message content ever
traverses Apple.**

Turning push off, or a new token from APNs, unregisters the old token from each
of the client's own relays. The app keeps each removal on the device until that
relay answers it with `ok` (`push unregistered`), so an opt-out or rotation made
while a relay is unreachable reaches it on the next authenticated connection,
even after a relaunch. A clean slate cannot do this for the old mailbox, whose
key is gone; a relay that was offline then keeps the old token until APNs
reports it invalid.

The cost is **metadata, not confidentiality**. This centralizes the *wake signal*:
the official gateway learns `device token ↔ "this mailbox has mail at time T"`, and
Apple sees push-delivery metadata — more than the blind relay alone. Pushes are
coalesced per mailbox to blunt deposit-driven timing leakage. Group chats extend
the same wake signal to group readers: the gateway learns `device token ↔ "this
group has a new entry, coordinator receipt, or dissolution at time T"`, which
also reveals which registered tokens read the same group. This is a deliberate,
documented exception to the project's "no new network services beyond the relay"
rule and to the relay's "learns only public keys" property (now also a device
token, on the official deployment only). The push asks iOS to run Pigeon's
notification service extension, which only moves still-encrypted envelopes into
the on-device spool (see Background delivery above); the visible alert stays the
relay's fixed, content-free text. Decrypting in the extension for richer
notifications would require loosening the biometric vault and is explicitly out
of scope.

---
Continue with the [attacker model, known limitations, and audit readiness](SECURITY_REVIEW.md).
