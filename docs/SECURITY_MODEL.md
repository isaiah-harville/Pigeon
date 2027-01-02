# Pigeon security model

> **Status: pre-release prototype, not independently audited.**
> This document describes the design and current implementation of Pigeon's
> security. It is a working model for implementation and review, not an audit
> report. Don't rely on Pigeon against a real adversary yet. See
> [Audit readiness](SECURITY_REVIEW.md#audit-readiness-pre-audit-notes).

Pigeon is a source-available messenger. Its protocol and relay packages are
open source. It carries messages over federated relays on the internet.

A relay is a self-hostable zero-knowledge mailbox. It stores and forwards
end-to-end ciphertext, addressed by a digest of the recipient's public key, and
never sees plaintext.

Relays learn connection metadata, such as endpoints, timing, and who
exchanges messages with whom, but no content. Pigeon never trusts a relay for
confidentiality, authentication, or integrity. Your identity is a key pair on
your device, and there is no central Pigeon service to register with.

---

## 1. Goals

- **Confidentiality.** Relays and network observers can't read message contents.
- **End-to-end encryption** between the people in a conversation. Relays in
  between forward ciphertext they can't read.
- **Mutual authentication** of peers by long-term identity keys.
- **Trust a person can verify.** Two people compare a safety number out of band
  to detect impersonation or a man-in-the-middle attack.
- **Forward secrecy and post-compromise security** at the conversation layer.
  Forward secrecy means a compromised key doesn't expose past messages.
  Post-compromise security means the conversation recovers after a compromise.
  A group recovers as commits update its members' leaves. A 1:1 chat doesn't
  commit after it opens, so it recovers only when it is replaced (§5.3).
- **Relay choice without weaker trust.** Relays are blind ciphertext mailboxes.
  Confidentiality, authentication, and integrity are all enforced end to end,
  below the transport.
- **Auditability.** Pigeon's own security-critical code is small and readable.
  It implements no cryptographic primitive and no protocol machinery. OpenMLS,
  RustCrypto, and CryptoKit provide those.

The protocol steps Pigeon adds on top of MLS have symbolic models in
[`formal/`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md).
The models cover first contact and card updates (§5.7), relay mailbox
ownership (§6.1), Welcome drops and invite links (§5.8), group relay
capabilities, registration, coordinator receipts, and recovery (§5.8),
attachments (§5.9), edits and receipts (§5.10), device lists (§4), groups of persons (§5.8), and the
identity move (§4).
ProVerif proves their authentication, secrecy, and replay properties against
an attacker who controls the network and, in most models, every relay. Some
models also give the attacker a removed or dishonest member.
The proofs assume ML-KEM-768 and ML-DSA-65 are secure. The models don't cover
MLS, the primitives, or the Rust and Swift code. `scripts/verify-protocols.sh`
runs them.

## 2. Non-goals for the current prototype

- Production-grade security guarantees. These wait on an external audit.
- Strong metadata privacy: who talks to whom, when, and message sizes and
  timing.
- Protection from a compromised or unlocked endpoint device.
- One identity synced across several devices. A user of the Pigeon app can link
  several devices (§4), and each keeps an identity of its own. An app that embeds
  `pigeon-client` can send 1:1 messages to every device of a person (§4), keep all
  of them in a group (§5.8), and share sealed history between them (§5.12).

---

## 3. Architecture overview

> For an illustrated, plain-language version of the flows below, see
> [How Pigeon Works](HOW_IT_WORKS.md). It covers identity exchange, opening a
> chat, message keys, and relays. Its SVG flow diagrams show what each
> party's keys do and what a relay can and can't see.

```
┌──────────────────────────────────────────────────┐
│ App (SwiftUI, iOS target, runs on Apple Silicon  │
│ Macs as an iPad app)                             │
│   onboarding · contacts and QR verify · chat     │
├──────────────────────────────────────────────────┤
│ Storage   encrypted at rest, ephemeral chats     │
├──────────────────────────────────────────────────┤
│ Relays   blind mailboxes and group relays        │
│          Move opaque ciphertext only.            │
├──────────────────────────────────────────────────┤
│ pigeon-core (Rust, via the SDK XCFramework)      │
│   MLS suite 0x0051 (OpenMLS) for 1:1 and group   │
│   chats · root binding in every leaf             │
├──────────────────────────────────────────────────┤
│ Identity (app)   ML-DSA-65 root seed in the      │
│                  Keychain, member id, safety     │
│                  number                          │
└──────────────────────────────────────────────────┘
```

The conversation endpoints, the MLS groups in `pigeon-core`, do the end-to-end
encryption. Relays learn routing metadata but never plaintext.

---

## 4. Identity and trust

- Each device generates a long-term ML-DSA-65 root identity key on first
  launch, with CryptoKit `MLDSA65` from a random 32-byte seed.
- The Keychain stores the seed as
  `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`. A `ThisDeviceOnly` item
  stays on the device and is left out of iCloud and backups.
- **Background delivery is always on.** To tell you about new messages while
  the phone is locked, a background relaunch must read the root seed to
  authenticate to the relay. So the seed is readable while locked, once the
  phone has been unlocked since boot. No setting turns this off
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)). An install
  that turned it off in an earlier build has its seed rewritten to this class
  on its next unlocked launch. The cost is a wider window for forensic
  extraction of the root seed from a phone that is powered on and was unlocked
  once. The ADR lists what that seed gives an attacker and what it doesn't.
  - A locked phone never decrypts a message.
  - A cold background launch can't open the vault. It moves envelopes into the
    spool described next, as the extension does.
  - On each content-free push, the notification service extension reads the
    same root seed from a shared `ThisDeviceOnly` Keychain access group. It
    signs the relay's challenge with ML-DSA-65 and moves envelopes
    into an app-group spool (`completeUntilFirstUserAuthentication`). It
    fsyncs each envelope before it acknowledges it to the relay.
  - Spooled entries are the relay's opaque ciphertext. The only new data they
    expose at rest is the recipient mailbox address in the session-envelope
    header, which the relay already sees. The sender field is zero.
  - The extension never decrypts and never touches core or MLS state. After
    the vault is unlocked, the app drains the spool through the live inbound
    path. It deletes an entry only after the core has durably consumed it.
  - While the app is open, it also drains the spool on each relay push and each
    time a relay connects, because the extension can take a message off the
    relay before the app's own connection does.
  - Plaintext and history stay behind the biometric-gated vault.
  - A phone with no passcode has no owner to ask for, so its vault key is
    stored without the presence gate. The first unlock after a passcode is set
    stores the key again behind the gate. A verified gated copy exists before
    the old item is deleted.
  - A locked startup only loads an existing identity. It can never generate or
    replace one before protected data is available.
- MLS signing, group capability, and group recovery private keys are always
  `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`. The app moves them to that
  class when it loads them. A process that loaded them before the screen
  locked can keep them in memory, so a running app still delivers durably. A
  cold locked launch can't load them and can't change group cryptographic
  state.
- **Pigeon doesn't use the Secure Enclave.** The root seed must reach the Rust
  core, the notification service extension, and a phone-to-phone move. A
  Secure Enclave key can't leave the enclave.
- The root key's member id (SHA-384, below) names the device's identity. Its
  relay mailbox address is a SHA-256 digest of the key (§6.1).
- People exchange public identities in person by QR code. They can also
  exchange them remotely as a `https://pigeonwire.app/contact` link that holds
  the same public contact card. A card imported remotely is marked **not
  verified in person**. The card is version 4, at most 600 bytes, and unsigned
  (§5.7). It holds the following fields:
  - the owner's 48-byte member id, the SHA-384 of `"pigeon.mls.member-id.v1"`
    and the ML-DSA-65 root key
  - the owner's 32-byte relay mailbox address
  - a name of up to 64 bytes
  - up to four relay URLs

  A version 1 to 3 card is refused with `Error::LegacyContactCard`.
- An app that embeds `pigeon-client` and has its own accounts can add a
  contact from a card that its key directory returns for an account. That
  contact is marked **vouched by** the directory, not verified in person,
  because the directory's operator could return their own card. If the
  directory later returns a different key for the account, the client adds a
  separate contact and a `DirectoryKeyChanged` event. It never replaces the old
  contact. Comparing safety numbers upgrades a vouched contact to verified in
  person
  ([ADR 0008](adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).
- Such an app's directory can also state every device of an account in a signed
  list ([ADR 0018](adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)).
  The Pigeon app has no directory and uses none of this.
  - The signature is ML-DSA-65 over `"pigeon.device-list.v1"` and the list's
    bytes. The app pins one public key, or two while its server changes keys. The
    client checks the signature before it reads the list.
  - A list has a version. The client refuses an older one, so a removed device
    can't return on a replayed list. It refuses a second list with the version it
    holds, and keeps the first.
  - A device speaks for the account only if the list names it and it names the
    account itself, inside its own encrypted chat. So nobody can list another
    person's device as theirs and have its messages count as their own. A device
    refuses a message for an account other than the one its own app gave it.
  - **Whoever controls the directory or its signing key can add a device that
    reads new 1:1 messages in that account's chats and writes as that person.** A
    chat shows a notice when a list adds a device to the one held. The first list for
    an account may have no notice, and a directory can give people different lists. The device never receives old
    messages from the list alone, but only as [below](#old-messages-on-a-new-device).
    The user can reject it: their devices stop
    writing to it and tell their contacts, who stop too. Only a device that the
    account had earlier can reject another. The directory can list a different key
    after that, with a new notice. Whoever holds the key can also sign a very high
    version, which blocks every later list for that account until the app pins a new
    key and drops the stolen one. Versions then start over.
  - A list raises no trust level and lifts no block. A listed device gets messages
    only in a chat with a person the user added or accepted. A person is shown as
    verified in person only while every one of their devices is.
  - The user's devices tell each other what the user sent, read, accepted, and
    blocked, and nothing about verification. A device takes such a copy only from
    one on its own account's list that named the account itself.
  - What waits for a device that takes nothing is bounded. If messages for it must be
    dropped, the sender's app hears of it, and the device learns how many it missed.
    The person's other devices are not affected.
  - Everyone a device writes to learns its account id. A relay doesn't, because
    the id is inside the encrypted message.
- In an app without accounts, a person's devices can vouch for each other
  ([ADR 0023](adr/0023-linked-devices-vouch-for-each-other.md),
  [design](design/linked-devices.md)). The Pigeon app uses this
  from 2.8.0. It asks for Face ID or the passcode before it links or removes a device, unless the
  phone has no passcode. An app that has read linked devices once goes on, because it must
  hear which were removed.
  - The device that links another signs it with its own root key, and the new one signs that
    it agrees. No key is shared or copied. Each device tells its contacts in its own
    encrypted chat which devices it knows of, and signs that. So a contact can prove to
    others what a device said, removals included.
  - The new device shows a QR code. One that the user has scans it and shows a code, which
    the user types on the new one and then confirms on the old one. Someone with a photo of
    the QR code can answer it, but the user then has no code to type.
  - A relay or a contact can't add a device, remove one, or bring one back. A statement
    about linked devices can't take over an account of a directory, or the reverse.
  - **Whoever has an unlocked device of the user can link and remove devices** until
    another device removes it. If two devices remove each other, each contact goes with
    the first removal it hears, so a thief who is first keeps that contact.
  - **Someone who has not heard of a removal believes the removed device**: a contact who was
    offline, one with an older app, and anyone it meets later.
  - A person can be talked into scanning a stranger's code and confirming it.
  - A new device is unverified, so its person is not verified in person any more until the
    user compares safety numbers with it. Each chat gets a notice.
  - A group whose members' apps all read linked devices holds people
    ([ADR 0024](adr/0024-a-group-holds-linked-people-and-an-old-one-is-replaced.md),
    [design](design/linked-people-in-groups.md)). A commit that changes a person's devices
    carries what one of those devices signed, and every member checks it. An admin can't add
    a device to someone or take one out of them. A removed device leaves the group, also as
    its owner, and can't come back. That needs some admin's app online, or any member's
    if no admin has a device left. A device that was in the group before it was linked, and
    did not run since, stays until an admin removes it by hand, and for good if it owns the
    group. `formal/linked_groups.pv` models it.
  - In every other group, linked devices are members of their own. A removed device that
    owns such a group can't be taken out of it. One that does not stays until an admin's app
    that reads linked devices is online, or an admin removes it by hand.
  - The owner can upgrade such a group: a new one with the same people takes its place, and
    the old one closes. Another device of the owner's can do it too, and leaves a lost one
    behind. It happens only once every member's app has answered, so nobody is put into a
    group that their app can't read. A stolen device of the owner's can start one as well,
    and takes along the members who had not heard that it was removed when they answered.
    They see it.
    `formal/group_upgrade.pv` models it.
  - A contact learns how many devices the person has, with their names and relays, and which
    were removed.
  - `formal/linked_devices.pv` models the statements, and `formal/device_linking.pv` and
    `formal/device_linking_other_way.pv` the code.
- The core derives a 60-digit safety number from the two member ids. Each
  side's 30 digits come from its member id, iterated 5,200 times through
  SHA-512 under `pigeon.safety-number.v2`. The halves are ordered by member id,
  so both phones show the same number. Two people compare it over a trusted
  channel to detect a man-in-the-middle attack. Changing the version in that
  domain string changes every safety number, and contacts must compare again in
  person.
- **Identity reset** generates a new key. It invalidates every existing trust
  relationship and can't be undone. It is, and must stay, visible to the user.
- **Upgrade from a classical identity.** An install from before post-quantum
  Pigeon holds an Ed25519 root. It starts at a full-screen notice and builds no
  services, so it sends nothing with classical keys. The notice lists what is
  erased (contacts, chats, history, groups, and display name) and what is kept
  (the relay list and app settings). It says that contacts must add each other
  again and compare safety numbers again. Only an explicit confirmation and
  device-owner authentication run the reset. A device with no passcode skips
  the authentication. The reset also deletes the Ed25519 seeds. Pigeon never
  reads an old key as a new one.
- A reinstall that loses the app container but keeps the Keychain identity
  stops at a recovery screen. To start fresh, the owner must authenticate. The
  app then erases the old store family and scoped keys and replaces both the
  root identity and the vault key. A checkpoint continuity marker also stops an
  existing install from recreating missing core state without telling the
  user.
- A phone-to-phone move needs the unlocked old phone and a new owner
  authentication.
  - Both phones compare a 12-digit code derived from an ephemeral ML-KEM-768
    key exchange (CryptoKit `MLKEM768`). The old phone sends a 1,184-byte
    encapsulation key, and the new phone returns a 1,088-byte ciphertext. A
    65-byte P-256 hello from an older build is refused with a message to update
    both phones.
  - Neither phone commits to its input before the other phone's code is
    fixed. So an attacker in the middle can learn the new phone's code, then
    try fresh encapsulations to the old phone until its code matches. That is
    about 10^12 tries while the person waits. A hash commitment from the old
    phone would leave one guess. This estimate comes from the
    [identity move model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
    review. It was not measured.
  - AES-GCM frames, one key for each direction, carry the root seed, scoped
    signing seeds, the live core checkpoint, contacts, and group metadata over
    a direct local link (MultipeerConnectivity). Pigeon uses that link for
    nothing else. Saved direct and group message history is left out.
  - Before it exports the checkpoint, the old phone seals the extension's spool
    and drains it. The extension can't acknowledge an envelope to a relay
    after that, so later mail waits on the relay for the new phone. If a
    spooled envelope can't be read, the move stops. Cancelling the move, or
    the next unlock after a crash, opens the spool again.
  - The receiving phone stages identity seeds in `ThisDeviceOnly` Keychain
    slots and stages the checkpoint under a random vault key. It activates
    only after it records a root-signed retirement receipt. The old phone sends
    that receipt after its Clean Slate completes.
  - A staged move that was never retired can be discarded only after an
    explicit warning and device-owner authentication. An old phone that is
    lost or offline can't authorize recovery of that identity.
  - If the old phone relaunches with a prepared move record, its session stays
    frozen before any core transaction or link resubscription. A corrupt
    record blocks restore. The app removes the record before the old session
    can resume after a cancelled move.
  - An app that embeds the SDK can move a client too, over a channel of its own.
    `exportState` marks the old client as exported in its vault before it reads
    the checkpoint. From then on that client refuses every command and never
    connects, also after a relaunch, until the app cancels the export. The app
    must not start the copy before the old device has erased its vault; the SDK
    cannot check that. The exported bytes hold the live MLS state, and the
    identity seeds when the vault holds them, in the clear.
- **The screen.** The app covers its whole scene, sheets included, while iOS
  records or mirrors the screen, and whenever it leaves the foreground, so the
  app switcher shows no chats. iOS reports a still screenshot only after it is
  taken, so the app can't block one.

> **How identity binds to a chat.** A 1:1 chat is a two-member MLS group. Each
> side accepts the other's MLS leaf only if the leaf's root key hashes to the
> member id it holds for that contact. The safety number is derived from those
> member ids, so comparing it authenticates the encrypted chat (§5.2). This
> binding is still in scope for the overall audit. See
> [Audit readiness](SECURITY_REVIEW.md#audit-readiness-pre-audit-notes).

---

## 5. Cryptographic design

Every chat, 1:1 or group, is an MLS 1.0 (RFC 9420) group. OpenMLS runs it
inside `pigeon-core` on suite `0x0051`
(`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`). A 1:1 chat is a group of exactly
two members. Pigeon doesn't implement the key schedule, the secret tree, or any
primitive. It adds the root binding in each leaf (§5.2) and the rules for
opening and replacing a 1:1 chat (§5.7). The app's at-rest storage uses Apple
CryptoKit. [ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md)
records the decision and its alternatives.

### 5.1 Primitives

OpenMLS uses these primitives for suite `0x0051`:

- **ML-KEM-768** (FIPS 203) for HPKE: Welcome secrets, commit path secrets, and
  invite mailboxes.
- **ML-DSA-65** (FIPS 204) for KeyPackage, leaf, commit, and root signatures.
- **HKDF-SHA384** for the MLS key schedule and HPKE.
- **AES-256-GCM** for message encryption.

Pigeon computes its own hashes for these values:

- **SHA-384** for the member id (§5.2).
- **SHA-256** for relay mailbox addresses (§6.1).
- **SHA-512** for the safety number (§4).

The app uses these CryptoKit primitives:

- **ML-DSA-65** (`MLDSA65`) for the root key, relay mailbox authentication,
  group relay capabilities, and retirement receipts.
- **ML-KEM-768** (`MLKEM768`) with HKDF-SHA256 for the phone-to-phone move.
- **AES-256-GCM** for at-rest storage (`SecretBox`) and move frames.
- **SHA-256** for checkpoint and move-archive integrity digests.

`pigeon-core` computes the relay mailbox address (SHA-256) and the member id
(SHA-384), and the app gets them through the FFI.

Every asymmetric primitive Pigeon controls is ML-KEM-768 or ML-DSA-65, with no
classical component
([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)). Two
classical exceptions are outside Pigeon's control, and neither carries message
content:

- **APNs provider tokens** are ES256 (P-256) JWTs, because Apple requires it.
  Only the official relay's push gateway signs them.
- **TLS to relays** uses the hybrid `X25519MLKEM768` group, because client TLS
  stacks offer no ML-KEM-only group. The terminal client offers only that
  group, and so does the SDK, which the app uses for every relay connection.
  Message confidentiality never depends on TLS. §6.1 says who checks a relay's
  certificate.

`deny.toml` refuses a direct dependency on a classical asymmetric crate.
The `no-classical-crypto` check in `xfmt.toml` refuses CryptoKit `Curve25519`,
`P256`, `P384`, and `P521` in Swift. `xfmt --check .` runs both, and so does CI.

### 5.2 Identity binding

A contact is named by its member id. The member id is the 48-byte SHA-384 of
`"pigeon.mls.member-id.v1"` and the member's 1,952-byte ML-DSA-65 root key.
Each MLS leaf carries extension `0xf002`, which holds the root key and the
root's signature over the leaf signature key. In a 1:1 chat, the extension also
names the member id of the one peer the leaf was issued for and the issuer's
clock in milliseconds. The leaf signs the extension.

A client accepts a peer's leaf only if two checks pass:

- The leaf's root key hashes to the member id the client holds for that
  contact.
- The leaf names this client as its peer.

The safety number is derived from the two member ids (§4), so comparing it
authenticates the chat. Group leaves use the same binding. See
[ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).

### 5.3 1:1 chats

- A 1:1 chat is one OpenMLS group with two leaves. The card owner creates it
  with one Add commit and sends the other side the Welcome. Neither side
  commits after that, so the chat stays in its first epoch.
- Each message key comes from the MLS secret tree and is deleted after use, so
  a later compromise doesn't expose earlier messages. A receiver keeps keys for
  up to 64 earlier messages from each sender, because relays can deliver
  out of order. It refuses a message more than 1,000 ahead. A message whose key
  was already used fails to decrypt, so a replayed message is refused.
- **A chat doesn't recover from a compromise.** The chat never commits after it
  is created. An attacker who copies a device's chat state can read later
  messages in that chat until the chat is replaced (§5.7).
- The sender of a chat message is inside the encryption, and the envelope's
  sender field is zero. A plain MLS message names its group id in the clear,
  and both directions of a chat share it, so a relay could link the two
  mailboxes. Once a peer's payload says it opens sealed messages
  (`accepts_sealed`, sent inside MLS), each message to it is **sealed**:
  AES-256-GCM under the chat's MLS exporter secret for
  `pigeon.pairwise-seal.v1`, with the recipient's mailbox address in the
  associated data. The receiver tries each chat's key, and the message inside
  must name the chat whose key opened it
  ([ADR 0016](adr/0016-one-to-one-messages-are-sealed-to-the-recipient.md)).
  The KeyPackage, the Welcome, and messages sent before the peer's first
  payload arrives are not sealed, so first contact still reveals both people.
  `formal/sealed_sender.pv` and `formal/sealed_sender_unlinkable.pv` model
  this.

### 5.4 Wire format

All cards, envelopes, and payloads use the shared `pigeon.wire.v1` Protocol
Buffer schemas under `crates/pigeon-core/proto/pigeon/wire/v1/`. The Rust core and the Swift app
encode them identically. A 1:1 chat crosses the wire as
`pigeon.wire.v1.PairwiseEnvelope`, which carries one of the following:

- a `PairwiseKeyPackage`, which holds a TLS-encoded KeyPackage and the sender's
  relay URLs as unauthenticated routing hints
- a Welcome, as a TLS-encoded `MLSMessage`
- a chat message, as a TLS-encoded `MLSMessage` that holds a `PrivateMessage`

The plaintext of a chat message is `PairwisePayload`. The first message of a
message request also carries the sender's card. A device that knows its account
adds a `PersonHeader` (§4), which clients at 2.5.0 and older ignore. Measured sizes are a card of
132 B, a KeyPackage envelope of 16,400 B, a Welcome of 28,501 B, a first
message of 3,572 B, and a later message of 3,450 B.

### 5.5 Why 1:1 chats use MLS

- **One post-quantum protocol.** Every asymmetric primitive Pigeon controls is
  post-quantum
  ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)). With
  1:1 chats on the same MLS suite as groups, there is one protocol, one
  binding, and one set of checks to review.
- **One core for every platform.** A Rust core can back future non-Apple
  clients without a new protocol implementation for each platform.
- **Cost.** First contact needs the card owner online once, for one round trip
  (§5.7). A message is about 3.4 KB.
- **License.** The reusable messaging-core and relay packages should stay
  open and copyleft, so nobody can take them closed.
  - `pigeon-core`, `pigeon-ffi`, `pigeon-mesh`, `pigeon-client`, the protobuf
    schema under `crates/pigeon-core/proto/`, and the `formal/` models are MPL-2.0. Closed apps
    can embed them, and changes to Pigeon's own files stay open.
  - `pigeon-relay`, `pigeon-cli`, and the test-only `pigeon-e2e` are
    AGPL-3.0-only. Anyone who offers a modified relay over a network must
    publish its source
    ([ADR 0007](adr/0007-the-sdk-path-is-mpl-2-0.md)).
  - The iOS app and app-specific code are source-available for transparency,
    local development, and security review, but aren't open source.
    Commercial use, redistribution as an app, and App Store or TestFlight
    publication need permission from the Pigeon maintainers.

### 5.6 Constant-time comparisons and key handling

Secret comparisons happen inside vetted code. AEAD tag checks and the key
schedule run in OpenMLS and its RustCrypto provider. ML-DSA-65 verification
runs in the `ml-dsa` crate in the Rust core and in CryptoKit in the app. Pigeon
makes one authentication decision in its own code. It checks that a leaf's
root key hashes to the expected member id and that the leaf names this client.
Both values are public, so the check is defense in depth, not a comparison of
secrets.

MLS secret state lives in the OpenMLS storage inside the sealed core
checkpoint. That state is epoch secrets, message keys, and KeyPackage private
keys. OpenMLS deletes a KeyPackage's private key when its Welcome is joined.
The core deletes a chat's group and keys when the chat is replaced or the
contact is removed. Pigeon's own secret handling covers only the root identity
seed in the Keychain and the sealed core checkpoint in the vault.

`pigeon-client` keeps each chat's state in a sealed file of its own, so a message
rewrites one chat. A commit writes the changed files under new random names,
then replaces the sealed index that names them all. That one rename decides which
generation there is, so no crash leaves a chat behind or ahead of the rest. The
files it replaced hold old message keys. They are deleted right after, or when
the vault is next opened if a crash came first. A file's name is part of what
its seal authenticates, and the index names each file once, so no old file can
stand in for a new one. Someone who copies the directory without the key reads
nothing in it. They can count the chats and see how large each one is and when
it was last used, but not whose it is. A client before `pigeon-client` 0.14.0
refuses a vault that this one has written.

### 5.7 First contact with a KeyPackage and a Welcome

Alice scans Bob's card. The card can't carry a KeyPackage or the 1,952-byte
root key, so opening the chat takes one round trip:

1. Alice's core issues a KeyPackage whose leaf names Bob's member id as its only
   peer. It sends the KeyPackage and her relay URLs to Bob's mailbox address
   on every relay on his card. Anything Alice writes before the Welcome waits
   in her checkpoint.
2. Bob's core checks that the leaf names him, creates the two-member group, and
   sends the Welcome to Alice's mailbox.
3. If Alice isn't Bob's contact, she becomes an incoming message request. Bob's
   device holds at most 50 requests, and it still answers with the Welcome.
   Alice's first message must carry her card inside the encryption. Bob's core
   checks that the card names the authenticated sender. Bob sees that one
   message. Anything else she sends before Bob makes her a contact, such as
   messages without a card because she already counts Bob as a contact, or a
   group invitation, is decrypted and held unseen in his checkpoint. It is
   raised in order when he adds or accepts her, and only then does she get
   delivery receipts. The core holds 64 items or 512 KiB from one person and
   4 MiB in all, and leaves the rest on the relay.
4. Alice accepts the Welcome only if all of these hold:
   - It answers her outstanding KeyPackage.
   - Bob's leaf root key hashes to the member id she scanned.
   - Bob's leaf names her as its peer.

   Her queued messages then go out.

If both sides send a KeyPackage and neither has a chat, the side with the lower
member id creates the chat. The other side sends its outstanding KeyPackage
again, or a new one if the first has expired, and waits for the Welcome. The
second copy opens the chat if the first never arrived. For example, the lower
side might have blocked the sender at the time and dropped the first copy. If
the lower side already created the chat from the first copy, it ignores the
second copy as already consumed. The issue-time floor refuses the second copy
if its bytes differ. A blocked member's KeyPackage isn't recorded as consumed,
so the same KeyPackage counts once that member is unblocked.

**Attacker model.**

- **The relay learns who starts a chat with whom.** A KeyPackage holds the
  sender's root key and travels with the sender's relay URLs, both in the
  clear, to the recipient's mailbox address. A relay can link that root key to that mailbox. Welcomes and chat messages name only a group
  id.
- **The card is unsigned.** A signature would be 3,309 bytes, and checking it
  would need the root key, which the card can't hold. The member id is the
  commitment instead. Changing a card's mailbox address or relay URLs only stops
  the chat from opening, because Alice accepts only a Welcome whose creator
  hashes to the member id she scanned. Changing the member id makes it a
  different person's card. That is the same as handing Alice someone else's
  card, and the safety number shows it.
- **A stranger learns that a device is online.** Bob's device answers any
  KeyPackage that names him with a 28 KB Welcome.
- **Strangers can't use up what contacts need.** Bob's device holds at most 50
  requests. A request is visible to Bob only once its first message arrives.
  When all 50 places are taken, the oldest request with no message gives up its
  place, so requests nobody sees can't shut out a real one. Someone who sends 50
  KeyPackages before a person's first message arrives can evict that person's
  request, and they have to ask again. A new KeyPackage replaces the last
  pending Welcome to the same person, and everything pending for requests has
  its own 4 MiB budget, apart from the 16 MiB that contacts and groups share.

**Replay and replacement.**

- Each contact records the newest issue time seen from the peer, from the
  peer's KeyPackage or the peer's leaf in the chat. A KeyPackage opens or
  replaces a chat only if its issue time is strictly newer. On replacement, the
  core deletes the old group and its keys.
- Removing a contact keeps that issue time in a list of the last 1,024 removed
  peers. So a replayed KeyPackage never replaces a live chat, and never reopens
  a chat removed within the last 1,024 removals.
- A Welcome is accepted only for this client's outstanding KeyPackage. OpenMLS
  deletes that KeyPackage's private key on joining. So a replayed Welcome is
  refused. A crossing KeyPackage that arrives after its Welcome is refused too.
- If either side removes and adds the contact again, or loses local state, its
  client sends a new KeyPackage. The other side replaces the chat on its own.
  Messages sent on the old chat in the meantime are lost.
- **Clock caveat.** Replacement needs the peer's clock to move forward. If a
  device's clock moves back, the other side refuses a new add from that device
  until its clock passes the recorded time. That costs availability, not
  confidentiality or authenticity.

**Card updates.** When a user changes relays, the app or `pigeon-client` sends
the new version 4 card inside each open chat as a `DirectContactCardUpdate`,
with the sender's clock in milliseconds. MLS authenticates the sender. Both
sides refuse an update whose card names any member id but the sender's. The
sender's core refuses to send one, and the receiver's core refuses to apply
one. The receiver takes only the relay URLs. It keeps the contact's name,
verification, and relationship, and it ignores an update no newer than the
last one it applied. A message request holds a card update until
the sender is a contact. The
[first-contact model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
proves that an accepted update names the chat's peer. It doesn't cover the
relay URLs an update installs.

### 5.8 Group chats on MLS

Group chats use MLS 1.0 (RFC 9420) through OpenMLS 0.9 in `pigeon-core`, on
ciphersuite `0x0051` (`MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`). The core
refuses a KeyPackage, Welcome, or group on any other suite.

- Each member's MLS leaf signature key is a separate ML-DSA-65 key.
- The leaf's credential is the member id, the SHA-384 of
  `"pigeon.mls.member-id.v1"` and the member's root key.
- Leaf extension `0xf002` carries the root key, the root's domain-separated
  signature over the leaf signature key, and the member's group capability and
  recovery keys.
- The group context names members by id. Every client rebuilds the full policy
  and checks it against the tree it holds. See
  [ADR 0003](adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).
- The OpenMLS signer calls back to the platform identity boundary. Private
  identity and MLS state never cross into Swift or `pigeon-ffi`.

The core persists these as one transaction: the OpenMLS storage checkpoint, the
authenticated group policy, the pending mutation, replay ledgers, application
events, and outbound effects. It releases no ciphertext or host-visible event
before that checkpoint commits. The app then persists replayable events in its
encrypted history before it acknowledges them to the core. This order means a
crash can't reuse an MLS state or lose the sender's local copy of a message.

**Membership and Welcome drops.** A group has at most 128 members, and its
membership can change. An owner can create a group alone and add members
later.

- One commit adds a batch of members with one Welcome. The policy checks each
  member and accepts or refuses the whole batch.
- The committing admin's core deposits that Welcome once on the group relay as
  a Welcome drop, under a random 256-bit locator
  ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
- Only after the relay confirms the deposit does the core send each new member
  a small locator notice. The notice holds the locator, the group relay URL,
  and the SHA-256 of the Welcome under `pigeon/welcome-drop/v1`. A contact gets
  it inside the 1:1 chat. An invite joiner gets it sealed to its reply inbox
  and signed by the invite mailbox key.
- The new member fetches the drop by locator before it is a member. It joins
  only if the bytes hash to the value in the notice. A relay that changes or
  swaps the Welcome can only stop the join.
- A member refuses a Welcome whose sender, the admin whose commit added it, is
  on its block list. It consumes the fetch, joins nothing, raises no event, and
  ends a join by invite link that the Welcome answers as rejected. A blocked
  member's messages in a group already shared still arrive, because every
  member must process them to stay in the group; apps collapse them
  ([ADR 0015](adr/0015-blocking-reaches-into-groups.md)). The app does not
  send typing in a group with a blocked member. A read receipt leaves out a
  blocked member's messages, in the app and in `pigeon-client`'s
  `mark_group_read`. The receipt is still an MLS message to the whole group,
  so a blocked member running a modified client can see when you read other
  members' messages; stock clients show each member only receipts for their
  own messages.
- The creation commit adds the largest batch whose commit, Welcome drop, and
  other effects fit the 16 MiB pending-effect budget. A 128-member group fits
  in one commit.
- Several invitations can wait at once, one for each person. Material that
  arrives while another change is being ordered joins the queue. Removing the
  person from the group, or removing the contact, cancels an invitation they
  haven't answered.
- **Coming back.** A former member can be added again. Their core accepts a
  Welcome into a group it already knows only if the group has the same owner,
  its epoch is past the last one the core saw, and the adder was an admin at
  that point or the user asked to join by link. So a Welcome from before a
  removal reopens nothing. Someone promoted after the removal can't bring a
  person back, because a Welcome doesn't prove the promotion; an earlier admin
  or an invite link can.
- If another admin's commit takes the epoch first, the batch goes back to the
  front of the queue and a later commit adds it.
- If the budget is short, the remaining invitees are added in more batches
  after the host acknowledges the previous batch's effects. The owner's sealed
  checkpoint keeps those invitees and their verified join material, and the
  group snapshot shows them.
- The core drops an invitee whose join material fails a check before it stages
  the batch. It reports the invitee to the owner with a `GroupInviteeNotAdded`
  event.

**Groups of persons.** When everyone's app reads it and uses one directory (§4), a
new group's members are persons, and each of their devices is a leaf. Policy
version 5 carries this in group context extension `0xf003`. Older groups stay as
they are. The Pigeon app has no directory, so its groups of persons are policy version 6,
where a person's own devices vouch for each other (§4).

- An admin's device commits a change of someone's devices, and the commit carries
  the proof: the directory's signed list, or an older device's signed statement
  that a newer one is not theirs. Every member checks it. Older groups ignore such
  proof, as older apps do. So an admin can't add
  their own phone as Bob's, or drop Bob's phone and say that his list did.
- A device joins as part of a person only if it named that account itself, in a
  leaf its root key signed.
- **Whoever controls the directory can add a device that reads a person's new group
  messages and uses their roles, the owner's included.** Every member sees a notice.
  The device gets no earlier messages. An older device of that person can reject it.
- **When the lists name none of the devices that a group's admins have in it, any member can
  remove those devices.** The group then moves to a new relay mailbox that the lost devices
  have no key for. Every member checks the lists. Whoever controls the directory can
  take over a group this way: they list a device of their own as the admin's only one.
  Adding a device to an admin gives them the same. Every member sees a notice for
  the devices that left and for the one that joins.
- Until the directory drops a lost admin device, whoever holds it unlocked has all of
  an admin's powers.
- While no admin device is in a group, a member who runs a modified client can shut the
  others out of the group's mailbox. They can't read more, choose members, or
  become an admin. The admin's next device can't be added then either, so unless that
  member lets the others back in, they start a new group.
- After the group moved, whoever holds a lost admin device can close the old mailbox to the
  others. Messages in it that a member had not read are lost, and the app is told.
- A removal never waits for another device to be added. A removed device loses its
  relay capability with the commit, like any removed member.
- A member whose app has not pinned the key that signed a list can't check the
  commit. Their group stops there: they send nothing and read nothing later until
  the app pins the key or refuses the commit. The app is told, and the group's state
  shows it. Refusing is for a key the app's directory never had: the group then goes on
  without the admin who used it. The members
  who applied the commit are not affected, and the removed device gets nothing.
- Any device of a person can edit or delete what another of theirs sent. A member
  takes such a change only while the list it holds names all of that person's devices
  in the group. Otherwise only the device that sent a message can change it.
- No device is a member the group can't remove. The relay's permanent controller is
  a public key computed from the group's coordination id, and nobody has its
  private key.
- A person's devices count once for a delivery receipt and once for a recovery
  endorsement. A read receipt shows the person's other devices what was read.

**Roles and dissolution.** The owner identity never changes. It is always an
admin and can't be removed or demoted. Authenticated policy commits enforce
these rules:

- Admins change membership.
- Only the owner changes the name and the relay.
- A member can leave.
- Only the owner dissolves the group.

Dissolution is final. After the dissolution commit is appended, the owner
revokes the group at the relay. The relay then refuses further appends,
coordinator submissions, and capability changes at once. It keeps read access
and the signed coordinator log for one group TTL, so offline members can still
receive the final commit. Each roster change advances the MLS epoch. Joiners
get no message keys from before they joined, and former members get no epoch
keys from after they were removed.

**Relay and coordinator.** Each group picks one relay deployment. Its group
endpoint provides the opaque ciphertext mailbox and a coordinator that orders
concurrent MLS commits. Coordinator receipts are ML-DSA-65-signed and bound
into the group policy. The coordinator isn't trusted for confidentiality or
authorization. Clients validate receipts, MLS commits, and policy transitions.
A malicious coordinator can delay, drop, replay, or withhold progress. It
shouldn't be able to forge a valid transition or decrypt content.

**Controls in 1:1 chats, and leaving.** Before a new member can authenticate to
the group mailbox, join requests, join material, and Welcome locator notices
travel as control messages inside the members' 1:1 chats. A member's leave
travels in the group instead:

- The leave is an MLS self-remove proposal, signed by the member's leaf and
  encrypted to the group's epoch, stored as a group mailbox entry.
- Any online admin can commit the leave. The owner doesn't need to be online,
  and the admin doesn't need a 1:1 chat with the member who leaves.
- The member who leaves is the proposal's authenticated MLS sender, never a
  field the entry claims.
- The relay sees from the clear MLS header that the entry is a proposal, not an
  application message.

The core rejects a signed addressed control that arrives outside its
authenticated 1:1 wrapper. It refuses a command that would address a control
to someone with no 1:1 chat. It issues join material only to the contact that
signed the request. Normal group messages are encrypted once with MLS, not sent
separately to each member.

**Out-of-order messages.** As in a 1:1 chat, a member keeps the keys of up to 64
earlier messages from each sender in each epoch it can read, the current one
and the 8 before it. OpenMLS's default is 5. The higher number means someone who
copies a device's group state can read up to 64 skipped messages from each
sender that hadn't arrived, instead of 5. In exchange, a message that overtakes
others doesn't make them unreadable. Clients also drop live signals, such as
typing, until they have read the group's backlog.

**Cursors.** Clients persist a coordinator receipt sequence separately from the
group message cursor. A wake drains both bounded streams until they are empty.
A receipt can be correctly signed but carry a candidate that fails MLS or
policy validation. The client consumes that receipt in a transaction and emits
a security-warning event. So a malformed entry can't block every later
sequence, and the client never treats it as valid group state.

**Where a new member starts.** The relay deletes a coordinator entry after one
group TTL (30 days by default), so it may no longer have a group's first ones
when someone joins. So a Welcome names the last change that the admin who made it
had read, by its place in the order and its receipt hash. The new member starts
after that change, which is before the one that added them. The place is in a
GroupInfo extension (`0xf004`), an extension point of MLS
([RFC 9420 §12.4.3](https://www.rfc-editor.org/rfc/rfc9420#section-12.4.3)). MLS
signs it with that admin's key and encrypts it to the new member, with the group
state that the member takes from the same admin. It can't be moved to another
Welcome, and every way of joining carries it.

- The client refuses a Welcome that a member other than an admin of the group
  signed.
- From there each entry must follow the one before it, as for everyone. The relay
  can't pick the start, and what an entry claims about itself doesn't matter.
- Without a place, the only start is the first entry. Older clients name none and
  ignore one. An admin who has read no change names none, as when creating the
  group.
- When a member has read nothing since they joined and the relay gives them a
  later entry than the next one, the client doesn't take it. It emits a security
  warning once, and the group's connection stays offline. The code is 3, or 1 if
  what it got is the next entry but follows another history. The group's owner can
  remove the member and add them again, from a client that names the place.
- A relay that keeps every entry from a member can stop them from following the
  group, and the client can't tell. It can't make them skip a change.

**One relay per group.** Group delivery uses the group's relay. The policy also
holds `mesh_enabled`, an old setting for nearby delivery that no longer does
anything. It is authenticated and released apps read it, so clients keep the
value a group has, and new groups set it to false.

**Delivery receipts.** Group delivery receipts are MLS application messages, so
only members can read which messages they acknowledge. A member queues receipts
durably. It sends them as one batched acknowledgement for each group after an
interval that grows with group size: 2 seconds, or half a second for each
member, whichever is longer. It sends at once when 128 receipts are queued. The
relay sees each batch as one more opaque group entry from that member's
capability. Batching limits mailbox growth and limits how precisely the relay
can tell when each member read the group.

**Relay capabilities.** Every roster entry authenticates four keys for that
member in the MLS group-context policy: the Pigeon root identity, the MLS
signature key, the relay capability key, and the recovery key.

- A membership commit replaces the relay's complete capability set. It doesn't
  edit single grants.
- Only the admin whose commit the coordinator ordered sends that replacement.
  Every other member, admins included, waits to authenticate with its new
  capability.
- The app shows the membership event only after the group's relay confirms
  that replacement. So a removed member's old read and append capability is
  revoked before the app shows the removal as complete.
- A replaced capability can still authenticate, but only to read the
  coordinator log, for one group TTL or 16 later replacements, whichever ends
  first. A member that was offline needs the commit in that log to learn its
  new capability id.
- The commits are MLS ciphertext under each epoch's keys, so a removed member
  can read only the commit that removed it. Until those bounds end, it can see
  the count, size, and timing of later commits
  ([ADR 0009](adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md)).

**Recovery when the coordinator is down.** If the group's coordinator is
unavailable, any current admin can propose a replacement relay and
coordinator binding.

- The proposal commits to the exact group, MLS epoch, policy revision and hash,
  roster hash, last coordinator receipt, and the hash of the replacement
  capability set.
- When the group has delegated admins, a strict majority of those non-owner
  admins must sign with their policy-bound recovery keys. The owner is the only
  endorser only when the group has no delegated admin.
- Proposals and endorsements travel as application data inside the existing
  MLS group, over its current group mailbox. Recovery can go ahead without the
  owner while that relay is reachable. A relay outage blocks proposal delivery
  until the connection returns.
- A recovery takes the epoch from a change of the same admin's that the old
  coordinator hasn't ordered. An admin with a change or a recovery in flight
  drops it when another commit becomes canonical, and follows that commit.
- The result is an ordinary MLS epoch change. Stale, replayed, minority, or
  removed-member certificates fail closed.
- Endorsing admins' devices sign a matching proposal on their own, with no
  prompt and no check that the coordinator is really down. So one malicious
  admin can move the group's ordering to a coordinator it runs. That
  coordinator can delay, drop, or fork commits, but it can't read them.
- **Known gap: a member can block a recovery.** The proposal names the
  replacement coordination id, and every member reads it. Registration on a
  relay is first come, so a plain member can register that id first. The
  admins' registration is then refused, and the recovery stalls. The member
  gains no access to the group. The
  [group coordination model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
  finds this trace.

Recovery restores the authority to coordinate. It doesn't restore a
connection.

### 5.9 Attachments

Photos, videos, and files are encrypted out of band and named by a pointer in
the MLS message
([ADR 0011](adr/0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md),
[design](design/attachments.md)).

- **Encryption.** Each attachment has a fresh random 256-bit key. The plaintext
  is split into 1 MiB chunks; the last is zero-padded to a power of two (at
  least 1 KiB). Chunk `i` of `n` is sealed with AES-256-GCM, nonce `0^32 ||
  u64be(i)`, associated data `"pigeon/attachment-chunk/v1" || u32be(i) ||
  u32be(n)`. A fresh key makes counter nonces safe, and binding `n` stops
  truncation and reordering.
- **Commitment.** Each sealed chunk is a blob named by
  `SHA-256("pigeon/attachment-blob/v1" || blob)`. The locators and the key ride
  in the MLS-authenticated `AttachmentPointer`, so every reader decrypts the
  same bytes even though AES-GCM is not key-committing.
- **Bounds.** The core parses each pointer where it enters, from a host command
  or a decrypted message: at most 100 chunks (100 MiB), 10 attachments and
  64 KiB of pointers per message, a 16 KiB thumbnail, and bounded type and name
  strings. Opening checks every locator, tag, chunk length, and padding byte,
  and fails the whole attachment on any error.
- **Relay.** Blob protocol 1 on `/blob/ws` stores a blob only if it hashes to
  its locator. A 1:1 blob is charged to the recipient's mailbox and its sender
  is anonymous. A group blob needs an ML-DSA-65 signature by a current append
  capability over `"pigeon/blob-put/v1" || coordination_id || capability_id ||
  locator || u32be(readers)`. Reads need only the locator. Blobs are deleted
  after three fetches per reader or after their TTL (30 days by default). A 1:1 blob
  counts as 15 readers, whatever the chat: the most devices two people can list,
  without the one that uploads. The sender is anonymous, so the relay takes no
  count from it. A fixed number bounds what a stranger's upload can cost, 45
  downloads and one TTL of the recipient's quota, and does not show how many devices a chat has.
- **Where the app fetches.** The relay in a pointer is the sender's claim, and
  connecting to a server shows it the reader's IP address. So the app fetches a
  1:1 attachment only over `wss://` from a relay this device uses or dropped in
  the last 60 days: a contact can store a blob until a dropped relay is no
  longer read (30 days), and the relay keeps it for 30 more. It fetches a group
  attachment only from the group's current relay or one the group used before.
  Any other attachment shows as no longer available, and the app doesn't
  connect.
  `pigeon-client` allows the user's own relays, those of their other devices, and
  any of their groups' relays, current ones and ones left in the last 60 days, and
  refuses the rest with `UnknownRelay`. A contact stores an attachment once, on a
  relay of one of the user's devices, so the relay that one device uses can learn the
  network address of the others. The other devices' relays come from the signed
  list and from the devices themselves. A device that the user rejects counts as having
  left its relays. The client uses `ws://` only for a relay the user set up that way.
- **Hosts.** Photos are re-encoded without metadata by default, and videos are
  transcoded with metadata removed. Hosts decode images with pixel caps and
  never use a received file name as a path. The app seals received media under
  the vault key with `completeFileProtectionUntilFirstUserAuthentication` and
  surfaces a failed save. The notification extension never sees a pointer.

The app names stored media by SHA-256 under `pigeon/attachment-media-id/v1`
over the whole encoded pointer, and it skips a download only when media
under that name is stored. So a member who sends a pointer that shares
another member's first chunk gets media of its own, and the app never shows
those bytes as the other member's attachment. Media that an earlier build
stored keeps the name it is saved under, the hex of its first chunk locator.
The
[attachments model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
checks this.

What an attacker gains: a relay, or anyone who can read its disk, learns each
blob's padded size, its scope, a group blob's reader count, and when it was stored and
fetched. The relay also sees which connections fetch a blob, so it can guess how
many devices or members read it. Anyone with a contact's card can fill that contact's blob quota until
the TTL. A group member, who holds the key, can read the group's attachments,
as it can read the group's messages.

### 5.10 Edits, deletes, read receipts, and typing

Each is an MLS application message in the chat it concerns, so MLS encrypts it
and authenticates its sender like any text
([ADR 0014](adr/0014-message-changes-and-presence-ride-in-mls.md)). A 1:1 chat
carries `DirectEdit`, `DirectDeletion`, `DirectReadReceipt`, and
`DirectTyping`. A group carries `GroupEdit`, `GroupDeletion`,
`GroupReadReceipt`, and `GroupTyping`.

**The authenticated changer.** An edit or delete names the message it changes
by id. Nothing inside it names its author. The receiver decides with
`check_message_change` in `pigeon-core`, which every host calls:

- The changer is the sender that MLS authenticated for the edit or delete. It
  must equal the authenticated sender of the original, or in a chat with an account
  be another device of the same person (§4). A field that claims an author is never
  consulted.
- The window counts from when the receiver recorded the original, by the
  receiver's clock: 15 minutes for an edit, 24 hours for a delete. A sender's
  timestamp is never trusted.
- A deleted message can't be changed again. An edit to empty text is refused
  unless the message has attachments.
- A change whose original the receiver doesn't hold, or that fails a check, is
  ignored and never reaches history. `pigeon-client`'s own history, which the app uses,
  keeps it waiting instead, because the original may still come from the user's store or
  another device. Once it comes from its sender or the store, the same check decides by
  that copy's date. If only another device of the user told of it, the change shows if it
  was in time by the date that device gave.
- In `pigeon-client`'s own history, the window counts from the earliest time that any of
  the user's devices recorded the original, as far as the store tells. Each device checks
  again when it reads the store, so all of them end with the same answer
  ([design](design/multi-device-history.md#time-limits-on-changes)). Until a device has
  read the earlier copy, it can show a change that is too late. A device with an older
  version of the client doesn't check again. **Known gap:** a message that a device knows
  only from another device of the user has no trusted time, so the window isn't always
  enforced for it. This concerns apps that approve new devices for old
  messages and have no store, such as the Pigeon app without iCloud history.

The core keeps no message history
([ADR 0006](adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)),
so each host runs the check against the original it stored. The app, the
terminal client, and `pigeon-client` hosts all call the same function, through
`pigeon-ffi` for Swift.

**What changes on the receiver.** An edit carries the whole new text and never
changes attachments. A host keeps at most 20 earlier versions. A delete drops
the message's text, earlier versions, attachment pointers, and reactions, and
the app deletes the stored media. Reactions that arrive later for a deleted
message are ignored.

**Receipts and typing.** A read receipt names at most 128 message ids, and a
host sends at most one every 2 seconds per chat. The core reports a group
receipt only for the reader's messages that this device sent. A per-chat
setting turns read receipts off in both directions. Typing has no setting. A
host never sends it to a blocked contact, in a group with a member it blocked,
in a message request, or for a chat that is not on screen.

**Delivery class.** `OutboundItem.delivery` tells the host how a relay should
carry each item: edits, deletes, and read receipts are `QUIET` (stored, no
push), and typing is `LIVE` (never stored, never pushed). §6.1 covers what the
relay learns from the class. None of the four makes a notification.

What an attacker gains: a relay that drops quiet items hides edits, deletes,
and receipts, as it can drop any message. A member can't edit or delete another
member's message. A read receipt tells the sender when you opened the chat,
and the per-chat setting is the control. Each lost typing message still uses
an MLS generation, so very long typing with nothing else delivered could push
the next message past the 1,000-generation limit (§5.3).

### 5.11 Link previews

The sender's app builds a link preview and sends it inside the MLS message as a
`LinkPreview`: URL, title, site name, description, and an optional index of an
image attachment in the same message
([ADR 0013](adr/0013-the-sender-builds-link-previews.md)). Receivers never
fetch the link. The app, `pigeon-core`, and `pigeon-client` have no code that
does.

- The core accepts a preview only if its URL is an http or https link that the
  message text shows. The URL is at most 2 KiB, the title and site name 512
  bytes each, and the description 1 KiB. An image index must name an `image/*`
  attachment of the same message. The core checks this on send and on receipt.
- The app fetches only the first web link in the composer, with an ephemeral
  session that sends no cookies, at most 512 KiB of HTML, 3 redirects, and
  8 seconds. It refuses IP-literal hosts, hosts with no dot, and `localhost`,
  `.local`, `.localhost`, `.internal`, and `.home.arpa` names, on the first
  request and on each redirect. It does not resolve names first, so a public
  name that resolves to a private address is still fetched. It never previews
  Pigeon's own links, and it sends no preview image.
- The sender can remove a preview before sending, or turn previews off under
  **Menu**, **Privacy**. Received previews always show.
- The card always shows the URL's real host, in its ASCII (`xn--`) form. A
  punycode host is flagged, and the app asks before it opens one.

What an attacker gains: a sender can write any title and description, which is
why the host is shown beside them. The linked site sees the sender's IP address
once, when the sender's app builds the preview. A recipient's address never
reaches it unless they open the link.

### 5.12 History kept by the client

A host that embeds `pigeon-client` can ask the client to keep its messages
([ADR 0018](adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md),
[design](design/multi-device-history.md)). It is off by default. The Pigeon app turns it
on for this device alone, from 2.7.0. It copies history to iCloud only once the user asks for
it, and to a [linked device](#old-messages-on-a-new-device) only once the user approves that. The
terminal client keeps its own history.

- Each message, edit, deletion, and read mark is sealed on its own with
  XChaCha20-Poly1305. The entry's name and key id are associated data, so a store
  cannot move one entry into another's place. HKDF-SHA-256 derives separate keys
  for sealing and for names.
- On the device, the entries are in an SQLite database under a key derived from the
  open vault. The database's other columns are keyed tags.
- A host can file notes beside the messages. They are sealed in the same database and never
  leave the device. The app's hold delivery marks, and the whole of a message that history
  does not hold. The app writes no message that is sent in an ephemeral chat. An edit of,
  or a reaction to, an earlier message is recorded with that message. When someone edits an
  ephemeral message after the chat stopped being ephemeral, the new text is sealed on this
  device and never goes to a store, and the app does not show it again after a relaunch.
- A chat's ephemeral time can end. After that, the app does not quote a message from it in
  a reply, sends a late message from it without its quote and does not record it, and
  does not send an unsent relay recommendation from it again. **It can't do
  the same for what arrives.** A 1:1 quote is only text, and a message does not say that it
  was written in an ephemeral chat. So a reply that quotes such a message, from an older app or from a phone
  that got the message late, or a message written before the end that arrives after it, is recorded like any
  other. The app does not guess. A group cannot be ephemeral, and a group reply names the
  message it answers and repeats none of it.
- A host can also put entries in a store that the user's other devices read, under
  a history key that those devices share. The history key opens entries and does
  nothing else. No other key is ever shared, except what a device needs to seal to
  the user's recovery key.
- The Swift package ships one such store, in the optional library
  `PigeonCloudHistory`: the user's private CloudKit database. The history key is the
  only Pigeon key that syncs, through iCloud Keychain, which is end-to-end encrypted
  with or without Advanced Data Protection. Without iCloud Keychain, or on another
  Apple Account, a device gets new messages only. The Pigeon app reaches it through one file,
  `HistoryCloud.swift`, and only in a build with the iCloud entitlement. The checks
  `one-door-to-icloud`, `icloud-entitlement-and-container-match`, and
  `only-history-keys-sync` in `xfmt.toml` refuse CloudKit and synced Keychain items
  anywhere else.
- In the app, iCloud history is off until the user turns it on, and the choice is sealed on
  the phone. Unlocking and messaging never wait for iCloud. The app opens its history for
  this device first and gives it the store afterwards. When the user stops syncing, a gate in
  front of the store closes at once, so a sync that is under way sends nothing more. Deleting
  the copy is written down before it starts, and goes on at the next launch if it was cut
  short.
- While iCloud history is on, the app also copies the photos and files it holds into the
  history, where they are sealed like everything else. It copies only the files of messages
  that history holds, so none that were sent while a chat was ephemeral, apart from what
  arrives late. The names of contacts are copied, also of those with an ephemeral chat. A phone that is nearly full copies no
  files, so that it can still save messages.
- An imported edit or deletion counts only from the original's authenticated
  sender. An import never changes the text of a message that the device received
  itself, and never marks a contact as verified in person.
- A deletion leaves a sealed marker, so a device that was offline cannot bring the
  message back.

What an attacker gains: a store sees how many entries there are, their padded
sizes, when each was written or replaced, and which key id each one has. It learns
no text, name, chat, or message id. It can withhold entries, and the client cannot
tell. If it withholds a deletion marker and returns the deleted entry, a new device
shows that message. Someone with the database file and no key learns the same
counts, and which entries share a chat and a day. Whoever holds a history key reads
every entry under it and can add entries, including deletions. A device that was
removed from the account but still gets the synced keys is one of them. With
iCloud, that is anyone who controls a device in the user's iCloud Keychain. People who
share one Apple Account share one history in the Pigeon app. Apple also
sees which iCloud user has history in the app's container.

#### Old messages on a new device

A device that keeps history can also give it to a new device of the same person
([design](design/multi-device-history.md#approval-on-an-older-device)). The attacker is
the app's server, which can list any device, and the relay. The Pigeon app has no such server.
There, only a device that the user linked can ask (§4).

- Nothing old leaves the older device until its user approves that one member id
  there: no message, count, name, or key. Before that it sends only random bytes.
- Both screens show a code from two nonces, both member ids, and the person. The new
  device commits to its nonce before it sees the other one, so a device that the server
  added shows the right code by luck once in 2^39 tries. It can throw a bad try away
  unseen, so each side starts over at most five times a day for one device. Listing a device
  again, or another one, gives five more, but each time the person's devices see a
  changed list. **This protects only a user who compares the codes**, so the client takes
  an approval only with the code that the prompt showed.
- Only a confirmed device that was on the list before the new one may give old messages.
  The client needs a list from the last ten minutes to approve, except for linked devices, and checks its own list
  before every bundle. A device that is dropped or rejected gets no more, but keeps what it
  got. "Not now" stops a transfer too, but not the few bundles that a relay already has.
  The client cannot tell if the server hides a newer list. A removed device whose
  removal is hidden still needed an approval of its own.
- The bundles are encrypted attachments to the new device's mailbox, with their keys in
  the 1:1 chat. The relay sees their number and size.
- Ephemeral chats, deleted messages, history keys, and all other keys stay behind.
- A new device does not approve who writes to it. **A device that the server lists as
  older can give it false old messages.** They keep a mark that names the device, never
  change what the new device received itself, and never go into the person's store.

`formal/device_approval.pv` models the code, the approval, and the transfer.

#### A recovery key

A user can write down a recovery key, which brings history back when every device is lost
([design](design/multi-device-history.md#recovery-key)). The attacker is whoever runs the
store or the app's account server, someone with an old recovery key, or someone with a
device the user lost.

- The SDK makes the key: 256 random bits. It shows it once and keeps no copy. **Whoever
  has it and the store reads the history**, so the host must not store, log, or send it.
- Devices keep an ML-KEM-768 public key and a MAC key derived from it. They seal their
  history keys to it with HPKE and MAC the result. Neither value opens anything.
- **The store or the account server alone** learns the number, size, and dates of
  sealed copies, and which belong to one recovery key. It can't read or replace the
  backup. It can withhold all or part of it, or return an old one. The app shows the
  user the date before a restore. The date comes from the copies, so a store that pairs
  new copies with old entries is not caught.
- **An old recovery key** still opens what was sealed before it was replaced, for someone
  who kept a copy of the store. When a device hears of the replacement at a sync, it makes
  a new history key, so the old recovery key opens nothing that it seals from then on. A
  store can hide the replacement from a device, which then goes on sealing to the old key.
  Where devices share their keys, one that has not heard yet can also rotate the history
  key. The others may write with that key until this device hears.
- **A lost device** that the user removed has the history keys of its time and the MAC
  key. Once every other device rotated, it reads nothing newer. With write access to the
  store it can plant keys and messages in the backup, or delete history, as any holder of a
  history key can.
- A restored device never writes under a key from the backup. It restores history and
  history keys only: no identity, no MLS state, and nobody the user can message or trusts.
  The host gets the list of people the user knew.
- Turning the backup off deletes it from the store. A copy that someone took stays
  readable with the key.
- **In the Pigeon app** the key is offered only while iCloud history is on. It is in memory
  while its screen is open and nowhere else. The privacy shield covers that screen in the app
  switcher and in recordings. iOS lets no app stop a still screenshot, so the app warns the
  user after one. The app copies the key only when the user asks, for this device only and for
  one minute. Any app that is opened in that minute can read it.

`formal/recovery_backup.pv` models the copies, the notices, and a restore.

---

## 6. Transport

Every message goes over a relay (§6.1). Transports move opaque ciphertext and
know nothing about encryption, which happens above them (§5).

Versions up to 2.4 also delivered 1:1 messages over Bluetooth LE and local
Wi-Fi. [ADR 0020](adr/0020-pigeon-delivers-only-over-relays.md) removed that. The
app no longer advertises itself or scans for nearby devices, except while you
move your identity to a new phone (§4).

- **Framing.** Each 1:1 item is a session envelope inside a packet, from
  `pigeon-mesh`. The envelope names the recipient's mailbox and leaves the sender
  blank. The packet's TTL is always 1, because released apps forward a packet
  with a higher one to nearby devices.
- **Opening a 1:1 chat takes one round trip.** The sender's KeyPackage and the
  card owner's Welcome each travel over relays. Messages written before the
  Welcome arrives wait in the sender's checkpoint. So the card owner must be
  online once before the first message is delivered (§5.7).

### 6.1 Relay transport

![Federated relay flow](diagrams/pigeon_04_relay.svg)

Two phones on different networks, for example both on cellular, can't connect
directly. Behind NAT or
carrier-grade NAT, a phone can dial out but can't be dialed in, so there is no
peer-to-peer path. Both phones must reach a common rendezvous point, which is a
server. That is how the internet works, not a Pigeon limit. Pigeon treats the
server as an untrusted federated transport, outside the security boundary.

Pigeon keeps the trust cost low:

- **The relay is a zero-knowledge mailbox.** Clients connect out to it, for
  example over WebSocket. They upload ciphertext addressed by a digest of the
  recipient's public key, and the relay stores and forwards it. It can't read
  messages. Confidentiality, authentication, integrity, forward secrecy, and
  the safety-number check are unchanged and enforced end to end, below it.
- **You choose your relays, and you can host your own.** The official relay is on
  by default. With every relay off, you receive nothing. A
  homelab, Kubernetes cluster, or small VPS is enough. The design is federated.
  Each user advertises the relays they can be reached at in their contact card,
  and a sender deposits only on that recipient's relays. Relays are independent
  and chosen by each user, like email or Nostr relays. There is no central
  party and no server-to-server protocol.
- **The system checks a relay's certificate for the app and the Swift SDK.**
  Both connect through the SDK, whose `rustls` stack hands the certificate to
  `SecTrust` through `rustls-platform-verifier`. They trust the roots the device
  trusts, including one that the user or an MDM profile installed. Whoever holds
  the key of such a root can stand between the device and its relays, and sees
  what a relay sees. A certificate for another host, an expired one, or an
  unknown root is refused, and nothing falls back.
  - The system can make requests of its own during the check. In the iOS 27.3
    simulator, `trustd` downloaded a missing intermediate certificate over plain
    HTTP from the address in the relay's certificate, and asked the CA about
    revocation (OCSP) for an extended-validation certificate. It made no request
    for a complete chain of an ordinary certificate. These requests show the CA,
    and the network, which certificate the device checks, and so perhaps which
    relay it uses. `URLSession`, which the app used before 2.6.0, caused the same
    requests. A relay avoids both with an ordinary certificate and a complete
    chain.
  - A relay picks the address in its certificate, so such a download can show
    the device's IP address to a server that the relay names. The relay already
    has that address. `trustd` refuses addresses on the device and on private
    networks, and gives up after 3 seconds each and 9 in all. Meanwhile the
    SDK keeps serving its other relays.
  - A certificate that chains to the host's own `relay_ca_file` is checked by
    rustls, inside the SDK. That makes no request.
  - The terminal client, the Python package, and `pigeon-client` by default trust
    the WebPKI roots built into them, make no such request, and ignore the
    system's roots.
- **Relay URLs are unauthenticated delivery hints.** The card's relay list is
  unsigned (§5.7), and so is the list that travels with a KeyPackage. A wrong or
  malicious relay can see that ciphertext for a mailbox exists, or drop it as a
  denial of service. It can't read content or change trust, which rest on the
  member id and MLS. Reading a mailbox still needs a signed challenge that
  proves ownership of its key, so a relay can't hand your mailbox to anyone
  else.
- **Every 1:1 item goes to every relay on the card.** A client deposits each
  1:1 item on every relay on the recipient's latest card. Until a chat opens, a
  card's mailbox address is only a claim. So a card doesn't choose a mailbox's
  relays if it claims a mailbox that an opened chat owns, or a mailbox that
  another unopened card also claims.
- **The app connects to a contact's relay only to use it.** Any connection
  shows that relay your IP address. Listing or opening a chat makes none. The
  same goes for every client built on `pigeon-client`: the terminal client and
  apps that embed the SDK.
  - It connects to send that contact a 1:1 item, and disconnects once a relay
    has stored it. Delivery and read receipts are items too, so receiving a
    message or reading a new one connects. After a typing indicator, the
    connection stays open for up to two minutes for the next one. If the
    relay drops a connection while nothing waits to be stored, `pigeon-client`
    does not reopen it.
  - It connects to ask to join a group by link. It then stays connected to the
    invite's relay, reading a reply inbox made for that request, until it has
    joined or the request ends.
  - It connects to upload an attachment, and when you check a relay that a
    contact recommends.
  - A group's members all stay connected to the group's relay, which may be a
    relay a contact uses. If you and a contact use the same relay, you stay
    connected to it to read your own mailbox.
- **A dropped relay is read for a while.** After you remove a relay, your app
  or client keeps authenticating to it and reading your mailbox there. It stops
  when every contact has acknowledged your new card and the relay has nothing
  left, or after 30 days at most, the relay's default storage time. Until then,
  that relay keeps seeing your connections. The notification service extension
  reads it too. Moving your identity to a new phone carries the list, so the
  new phone reads it instead.
- **Mailbox addresses are key digests.** A 1:1 or invite mailbox address is
  `SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`, 32 bytes. So
  relay addresses stay small while keys grow to 1,952 bytes.
  - To read a mailbox, a client answers the relay's random 32-byte nonce with
    the full public key and an ML-DSA-65 signature over
    `"pigeon/mailbox-challenge/v1" || nonce`. The domain string stops a
    signature over relay-chosen bytes from passing as any other Pigeon
    signature.
  - The relay checks that the key hashes to the address before it verifies the
    signature, in one function.
  - The signed message doesn't name the relay. A malicious relay could forward
    another relay's challenge and use the answer there to read and acknowledge
    that mailbox's ciphertext. The content stays end-to-end encrypted. The
    [mailbox ownership model](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
    reproduces this forwarding attack.
  - A depositor needs only the address, so the relay learns a mailbox's public
    key only from its owner.
  - Every relay check is ML-DSA-65: mailbox ownership, group capability
    registration and challenge, and coordinator receipts. The relay rejects a
    32-byte Ed25519 key as malformed. A relay upgraded from the Ed25519 release
    deletes the state that an Ed25519 key bound on first start, and logs only
    counts.
- **The relay sees metadata, not content.** It sees client IP addresses and
  endpoints, timing, message sizes, and that some sender is delivering to
  mailbox address X. A sealed 1:1 message (§5.3) names neither its sender nor
  its chat, so the relay cannot link it to the sender's mailbox except by IP
  address, connection, or timing. Group messages are not sealed: the group
  relay checks each member's capability. Padding and routing over Tor to hide
  IP addresses are planned, not implemented.
  - A message to someone with several devices (§4) is one entry for each, and the
    entries arrive together. So the relay can tell which mailboxes belong to one
    person. The copies for the sender's own devices could show it who talks to whom.
    They go over a connection of their own, 2 to 30 seconds later. That makes the
    link harder to see and does not hide it. The notice that tells a new device it
    was linked goes over that connection at once, because the user may close the
    app. The user's contacts hear of the new device at the same moment. So a relay
    that has both mailboxes sees entries of the same class go to both from one
    address, and can guess that the new mailbox is the user's. It could already
    guess that from the notes that link a device, which go back and forth between
    the two at once.
  - It also sees each item's delivery class
    ([ADR 0014](adr/0014-message-changes-and-presence-ride-in-mls.md)): a
    `quiet` entry is probably an edit, delete, or read receipt, and a `live`
    publish or group `signal` is probably typing. It never stores a live item
    and answers the sender the same way whether or not the recipient is
    connected, so a sender can't use it to learn who is online.
- **What the relay stores.** The relay journals each 1:1 envelope to local
  SQLite before it replies `published`, and senders retire their copy on that
  reply. It deletes the envelope on acknowledgement, expiry, or eviction. It
  commits group authorization, ciphertext, cursors, tombstones, and signed
  coordinator receipt chains to local SQLite before it acknowledges them. So a
  restart can't forget a revocation or reuse a coordinator sequence. The
  database holds no plaintext and no private client keys. It does keep
  group-level metadata and opaque content until TTL or cursor reclamation.
  Startup fails closed if the configured coordinator signing key doesn't match
  the stored log identity.
- **A new group registration costs proof of work.** Anyone can register a group
  without an account. So before it allocates a slot, a relay asks for a SHA-256
  proof of work bound to the signed registration. That raises the cost of mass
  registration but doesn't stop a well-funded attacker. The active-group limit
  and operator monitoring still matter. An idle group's lease expires and frees
  its active slot. The relay keeps the group's capabilities, authorization
  generation, cursors, and next sequence on disk. So a stale admin can't
  register the group again to reset them, and a current member can reactivate
  it. This retained state grows over time and needs a disk budget.
- **Invite inboxes hide who is joining.** A group invite link names a
  pseudonymous inbox key, not an admin's identity.
  - The joiner encrypts its request with HPKE (ML-KEM-768, HKDF-SHA384,
    AES-256-GCM) to the inbox's ML-KEM-768 key, with its root-signed intent
    inside the ciphertext. So the relay sees neither party's root identity.
  - Join material and the admin's reply are sealed the same way, each under its
    own HPKE info string, with the ticket digest as associated data.
  - The relay stores the request durably until an admin acknowledges it, and it
    can't approve a join.
  - Invite inboxes never register push tokens, so the relay can't link a public
    invite address to a device.
  - The issuing admin's app enforces revocation and use limits. A malicious
    current admin can already add anyone, so a link adds no protection against
    one. Current members still verify every MLS Add and capability rotation.
- **Group Welcomes are dropped once on the group relay.** An admin deposits each
  Add commit's Welcome on the group relay under a random 256-bit locator. Each
  joiner gets only the locator, the relay URL, and the Welcome's hash
  ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
  - The Welcome is encrypted to each joiner's KeyPackage, so the relay can't
    read it.
  - The relay learns which group deposited a drop, its size, the `readers`
    count, when it was deposited, and when and from which connection it was
    fetched. It already sees each new member connect to the group soon after,
    so this links nothing new.
  - Fetching needs only the locator, not membership. Anyone who learns a
    locator can download that ciphertext. It is still useless without the
    joiner's KeyPackage keys, and the joiner checks the hash.
  - Drops expire after `PIGEON_WELCOME_DROP_TTL_SECS` (7 days by default) or
    after three fetches for each reader, whichever comes first.
  - A malicious relay can drop or withhold a Welcome, which stops that join.
- **Relay compatibility is negotiated before mailbox access.** The app and
  relay exchange inclusive minimum and maximum relay protocol versions before
  any publish, subscribe, authentication, acknowledgement, or push
  registration. Both select the highest version in both ranges. A missing,
  malformed, or non-overlapping range fails closed. An incompatible relay is
  left out of delivery and new contact cards, but stays visible in settings for
  diagnosis. This version is independent of the app and relay
  release versions. Relay 0.8.0 accepts mailbox protocols 5 and 6 and group
  relay protocols 9 and 10. A malicious relay can lie about its range, so negotiation
  prevents accidental incompatibility but adds no trust and doesn't weaken
  end-to-end authentication.

> A relay is untrusted infrastructure. Someone who runs or compromises one gets
> metadata and can drop, delay, or replay ciphertext. That is a denial-of-service
> and traffic-analysis position. They never get plaintext, the ability to
> impersonate someone, or a trusted session. The member-id check on each MLS
> leaf and MLS message authentication gate those, and the relay can't forge
> either.

#### Push wake-ups through APNs, official relay only, on by default

Without push, relay delivery is WebSocket pull only. To receive, the app must
be running and holding an authenticated subscription to its mailbox. iOS
suspends or ends apps in the background, so a message can sit unseen in the
mailbox until you open Pigeon again. APNs is the only way Apple allows to wake
a suspended or ended app. Only the holder of the app's `.p8` key, the app
publisher, can sign an APNs push to the Pigeon bundle id. So push can't be
federated. The official Pigeon relay also runs a small APNs gateway.
Self-hosted and third-party relays leave it unconfigured and never push, and
their users get best-effort background reception.

An app that embeds `PigeonClientSDK` runs its own relay with its own APNs key,
and that relay pushes to that app the same way, with the app's own fixed alert
text. Its extension drains the mailbox with a Keychain copy of the root seed
and never opens the vault.
[ADR 0017](adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)
states what that copy exposes. An app that keeps its identity keys in its own
Keychain items makes no copy: the extension reads the root key itself
([ADR 0022](adr/0022-a-host-may-hold-the-vault-key-and-the-identity-keys.md)).

Push is on by default. Turning off **Push wake-ups** in **Relays** settings
falls back to best-effort background reception.

- When push is on, the app sends its APNs device token to each relay it
  advertises, after the existing mailbox-ownership handshake
  (`Subscribe → Challenge → Auth`). So only a mailbox's key holder can bind a
  token to that mailbox, and there is no new trust path.
- A relay without a push gateway answers `push not supported` and keeps
  nothing, but it has seen the token. The app sends no token to a dropped relay
  it is only draining.
- When an ordinary entry arrives for a mailbox with a registered token, the
  gateway sends a content-free visible alert, "New message" and "Open Pigeon
  to read your message." The alert has no sender, content, or count. A quiet
  entry or a live item never causes a push.
- The push runs the notification service extension, which spools the
  mailbox's ciphertext (§4). The app decrypts it after unlock through the same
  locked-receive pipeline. No message content ever passes through Apple.

Turning push off, or getting a new token from APNs, unregisters the old token
from each of the client's own relays. The app keeps each removal on the device
until that relay answers it with `ok` (`push unregistered`). So an opt-out or
token change made while a relay is unreachable reaches it on the next
authenticated connection, even after a relaunch. A Clean Slate can't do this
for the old mailbox, because its key is gone. A relay that was offline then
keeps the old token until APNs reports it invalid or it expires.

The two clients differ for a relay the user drops. The app does not ask it to
forget the token, so it keeps the token until APNs reports it invalid or it
expires. `pigeon-client` leaves the token there while it still reads the relay,
and takes it back before it stops. A relay that cannot be reached by then keeps
the token as above.

The cost is metadata, not confidentiality. Push centralizes the wake signal.

- The official gateway learns `device token ↔ "this mailbox has mail at time
  T"`, and Apple sees push delivery metadata. That is more than the blind relay
  alone learns.
- The gateway coalesces pushes for each mailbox to blunt timing leaks from
  deposits. Mail that arrives inside the interval gets one push at its end.
- The official relay stores each registration on disk, so alerts keep working
  after it restarts ([ADR 0019](adr/0019-the-relay-keeps-push-registrations-on-disk.md)):
  the mailbox address, the device token, and the day it was last registered.
  Whoever gets the relay's disk or a backup can link a push token to a mailbox,
  but reads no message. The relay deletes a registration when the app
  unregisters it, when APNs reports the token dead, or 90 days after it was
  last registered, and overwrites what it deletes. A relay without a push
  gateway stores none.
- Group chats extend the same wake signal to group readers. The gateway learns
  `device token ↔ "this group has a new entry, coordinator receipt, or
  dissolution at time T"`. That also shows which registered tokens read the
  same group.
- Push is a deliberate, documented exception to the project's rule of no new
  network services beyond the relay. It is also an exception to the rule that
  the relay learns only public keys. On the official deployment, the relay
  also learns a device token.
- The push asks iOS to run Pigeon's notification service extension, which only
  moves still-encrypted envelopes into the on-device spool (see background
  delivery in §4). The visible alert stays the relay's fixed, content-free
  text. Decrypting in the extension for richer notifications would need a
  weaker biometric vault, and it is out of scope.

**Muted chats and the generic alert.** A chat's mute setting stays in the
encrypted store on the phone, and no relay learns it
([ADR 0012](adr/0012-muting-a-chat-is-local-and-the-locked-alert-stays-generic.md)).
While the app runs and holds the vault key, it honors mute: a muted chat raises
no banner, sound, or notification, and still counts unread messages. While the
app is unlocked and in front, it hides the relay's alert and shows its own
banner, so each message alerts once. While the app is not running, the
extension can't tell which chat a push is for without decrypting, so a muted
chat's message still shows the relay's generic alert. A relay flag to silence
muted senders would tell the relay who muted whom, and is ruled out.

---

Continue with the [attacker model, known limitations, and audit readiness](SECURITY_REVIEW.md).
