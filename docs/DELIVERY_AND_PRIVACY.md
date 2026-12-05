# Delivery and privacy

[How Pigeon Works](HOW_IT_WORKS.md) covers keys, trust, opening a chat, and groups.

## Step 5 — The couriers (transports)

Everything above produces **ciphertext** — the locked box. It then travels over
whatever connection is available; multiple transports can run at once, and none
can read the box.

![One lock, three couriers: Bluetooth LE mesh, local Wi-Fi, and a relay mailbox](diagrams/pigeon_03_transports.svg)

### Bluetooth LE mesh — when you're nearby

In range, two phones talk directly with no internet or account. If a peer is just
out of range, nearby Pigeon devices forward the still-locked box onward — a
**mesh**. Each hop sees only ciphertext (plus a small amount of routing
metadata). This works on a plane, at a protest, during an outage — anywhere the
internet is absent or untrusted.

### Local Wi-Fi — same lock, more bandwidth

Devices on the same network can use this transport. The encryption is the same
as over Bluetooth; only the link changes. The LAN carries only ciphertext.

### Relay — when you're far apart *(zero-knowledge)*

![The relay mailbox: challenge-response to read, deposit, store, deliver, and delete after acknowledgement](diagrams/pigeon_04_relay.svg)

*A blind mailbox: it stores opaque ciphertext addressed by a digest of a public
key and never sees content or private keys.*

Two phones on different networks (e.g. both on cellular) usually can't connect
directly: behind NAT, a phone can dial out but not be dialed in. They need a
mutually reachable rendezvous on the internet. Pigeon's is a **relay** — a
deliberately dumb, **zero-knowledge** mailbox. What makes trusting it unnecessary:

- **Your mailbox address is a hash of your public key.** It is the SHA-256 of
  `pigeon/mailbox-address/v1` and your ML-DSA-65 root public key, 32 bytes. To
  *read* the mailbox you prove ownership by **challenge and response**. The relay
  sends a random nonce. You send your public key and an ML-DSA-65 signature over
  `pigeon/mailbox-challenge/v1` and the nonce, made with your **private** key,
  which never leaves the phone. The relay checks that the key hashes to the
  address and then verifies the signature. The relay only ever learns *public*
  keys.
- Anyone can **drop off** a locked box for your mailbox; the relay **stores and
  forwards** it (up to 30 days) until you fetch it, then deletes it once your phone
  acknowledges receipt. Pigeon drops each 1:1 message, and the first KeyPackage,
  at every relay on the contact's card, so one relay being down does not hold up
  the chat.
- The relay **never** sees plaintext, holds no keys, and cannot forge a message
  (integrity and authenticity are guaranteed end to end by MLS: every message is
  AES-256-GCM encrypted and signed with the sender's ML-DSA-65 leaf key). See its gray badge: *"Holds no keys."*

What a relay *can* observe is **metadata** — that some ciphertext was deposited for
some mailbox address, its size, and timing. That's not nothing, which is why relays are
**on by default, user-controllable** and **federated**: anyone can run one, you choose which, and you can
self-host. Reducing this metadata further (padding, sealed-sender addressing,
optional Tor) is on the [Roadmap](ROADMAP.md).

### Changing relays

![Changing relays: your new card goes to each contact inside the encrypted chat](diagrams/pigeon_10_relay_move.svg)

When you change relays, Pigeon sends your new card to each contact inside the
encrypted chat. A contact's app accepts it only if it names you, takes the new
relays, and keeps your name and verification. Your phone, including its
notification extension, keeps reading the old relay until every contact has the
card and that relay is empty, or for 30 days at most. If the app quits before
every contact has the card, it finishes on the next launch without sending
anyone the card twice.

---

## Step 6 — Notifications without leaking

A locked phone is the hard case. To *decrypt*, Pigeon must open its on-device
message store, which is sealed behind Face ID / your passcode — and you can't do
Face ID while the phone is asleep in your pocket. The design threads this needle.

### Today: notify now, decrypt at unlock

![Receiving while locked: the running app, a locked relaunch, and a push wake-up](diagrams/pigeon_05_locked_delivery.svg)

*A running app persists normally through screen lock; a cold background relaunch
buffers ciphertext without acknowledging it until the vault can open.*

Receiving while locked is always on; there is no setting for it
([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)).

1. If Pigeon was already running when the screen locked, its vault key remains in
   memory. It decrypts, records, and atomically persists normally using a file
   protection class writable after the first unlock since boot ([Apple Platform
   Security][appsec]). Only then does it acknowledge the relay.
2. If iOS cold-launches Pigeon in the background while locked, the presence-gated
   vault key is unavailable. Pigeon holds the locked box in memory and posts a
   **content-free** alert — just "New message," no sender, no preview. It
   deliberately does *not* acknowledge the relay, which retains the durable copy
   for redelivery.
3. On unlock, the vault opens; Pigeon decrypts and persists the buffered box, then
   acknowledges it.

A message Pigeon can never open (a bad signature, malformed bytes, a replay, or a
stranger with no contact card) is acknowledged as soon as it is rejected, so the
relay deletes it. Kept, it would sit in your mailbox until it expired, and enough
of them would fill the mailbox's queue and turn away real mail. A failure on your
own device, such as storage that cannot be written, leaves the copy on the relay
for a retry. So does a 1:1 message the chat cannot apply yet because it already
holds as many messages from a later MLS epoch as it can.

> Even the notification reveals nothing about who messaged you or what they said —
> a deliberate lock-screen privacy choice.

### Push wake-ups via APNs

*A content-free push wakes the phone; the message itself never travels through
Apple.*

iOS eventually suspends a backgrounded app, so for reliable delivery hours later,
Pigeon can use Apple Push Notification service (**APNs**,
[Apple developer docs][apns]) purely as a doorbell:

- Push wake-ups are **on by default and can be turned off**. When on, your
  phone registers an opaque APNs token with each of your own relays over the
  mailbox challenge. Only the app's publisher can push to the app, so only
  Pigeon's **official** relay has an APNs gateway; other relays refuse the
  registration, and the app ignores the refusal.
  Turning push off, or a new token, removes the old token from each of your
  relays, even one that was offline at the time.
- When a box arrives, the relay asks APNs to send a **content-free** alert.
  Pigeon's notification service extension runs on it, even while the phone is
  locked: it signs the relay's challenge, copies each still-locked box into a
  spool on the phone, and only then tells the relay to delete its copy ("spool
  and ack"). The extension never decrypts and never touches MLS state; the app
  opens the spooled boxes after you unlock, through the same path as live
  delivery. If the extension cannot run (no network, or the phone has not been unlocked since it started),
  the alert still shows and the relay keeps the box.
- Apple and the gateway see a **token, timing, and a blank wake** — never your
  message.

This trades a little "someone pinged this device" metadata for reliable
notifications. It is on by default, and you can turn it off in settings.
Confidentiality remains end-to-end.

---

## What an attacker can and can't do

**A snoop on the wire, a malicious or hacked relay, or your phone company *cannot*:**

- read your messages — they only ever hold authenticated ciphertext (AES-256-GCM
  under keys agreed with ML-KEM-768, [FIPS 203][fips203]);
- impersonate a contact you verified in person — the safety number and the
  member-id check expose a substituted key;
- recover past messages from a key stolen later — MLS already deleted it
  (forward secrecy, [Cohn-Gordon et al. 2017][signalanalysis]).

**They *can* still learn some things — and Pigeon says so plainly:**

- A **relay** sees metadata (that ciphertext moved for some mailbox address, its
  size, timing). Relay delivery is enabled by default and can be disabled in settings.
- Over **Bluetooth**, nearby devices can detect a Pigeon device's presence.
- If your phone is taken while **unlocked**, your messages are exposed — no app can
  protect an unlocked device in someone else's hand.

And the standing caveat: **Pigeon is pre-audit.** The building blocks (CryptoKit, MLS
through OpenMLS, ML-KEM-768, ML-DSA-65) are standardized, but the MLS
post-quantum ciphersuite code points are still provisional, and the Rust
ML-DSA-65 implementation (RustCrypto `ml-dsa`) has not been audited. Pigeon's
*assembly* of them — and its glue code — has not yet had an independent
security audit and must not be treated as proven-secure. See the
[Security Model](SECURITY_MODEL.md) and [Roadmap](ROADMAP.md).

---

## Where the secrets live

- Long-term and purpose-scoped **ML-DSA-65 identity keys** live in the iPhone
  **Keychain**, marked *this-device-only*: never synced to iCloud or included in
  backups. An explicit move between two unlocked phones can transfer them over
  a locally authenticated, encrypted channel; the old phone then retires its
  identity before the new phone activates it. The root/relay identity always
  uses `AfterFirstUnlock`, so locked delivery works
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)). MLS signing, group-capability, and recovery keys always use
  `WhenUnlocked`; a process that loaded them while unlocked may retain them in
  memory, but a cold locked launch cannot read them
  ([Apple Platform Security][appsec]).
- Evolving **MLS state** lives inside pigeon-core's atomic checkpoint.
  The checkpoint and message store are encrypted under a vault key sealed behind
  **Face ID / passcode**, so a cold background relaunch cannot open them while
  locked. A process that was already running retains the vault key in memory and
  can persist safely through screen lock.
- **No key is ever sent to any server.** Servers handle locked boxes only.

That's the whole system: exchange cards once and verify the safety number; agree
on a secret no one else can compute (an MLS KeyPackage answered by a Welcome,
with ML-KEM-768); authenticate who you're talking to (the member-id check); give
every message its own disposable key (the MLS secret tree); and let any courier carry the locked box, because none of them hold the
key to open it.

---

## References

Standards and specifications:

- <a id="references"></a>**RFC 9420** — *The Messaging Layer Security (MLS)
  Protocol*. <https://www.rfc-editor.org/rfc/rfc9420>
- **FIPS 203** — *Module-Lattice-Based Key-Encapsulation Mechanism Standard*
  (ML-KEM). <https://csrc.nist.gov/pubs/fips/203/final>
- **FIPS 204** — *Module-Lattice-Based Digital Signature Standard* (ML-DSA).
  <https://csrc.nist.gov/pubs/fips/204/final>
- **draft-ietf-mls-pq-ciphersuites** — post-quantum MLS ciphersuites, including
  `0x0051`. <https://datatracker.ietf.org/doc/draft-ietf-mls-pq-ciphersuites/>
- **RFC 9180** — *Hybrid Public Key Encryption (HPKE)*.
  <https://www.rfc-editor.org/rfc/rfc9180>
- **RFC 7748** — *Elliptic Curves for Security* (X25519, background for the
  classical key agreement Pigeon replaced). <https://www.rfc-editor.org/rfc/rfc7748>
- **RFC 8032** — *Edwards-Curve Digital Signature Algorithm (EdDSA)* (Ed25519,
  the classical signature Pigeon replaced). <https://www.rfc-editor.org/rfc/rfc8032>
- **FIPS 197** — *Advanced Encryption Standard (AES)*.
  <https://csrc.nist.gov/pubs/fips/197/final>
- **NIST SP 800-38D** — *Galois/Counter Mode (GCM) and GMAC* (the at-rest AEAD).
  <https://csrc.nist.gov/pubs/sp/800/38/d/final>
- **RFC 5869** — *HMAC-based Key Derivation Function (HKDF)*.
  <https://www.rfc-editor.org/rfc/rfc5869>
- **FIPS 180-4** — *Secure Hash Standard* (SHA-256, SHA-384, SHA-512).
  <https://csrc.nist.gov/pubs/fips/180-4/upd1/final>
- **Signal safety numbers** — Signal Support.
  <https://support.signal.org/hc/en-us/articles/360007060632>
- **Apple Platform Security** — Keychain data protection classes & APNs.
  <https://support.apple.com/guide/security/welcome/web>
- **Apple — Apple Push Notification service (APNs)**.
  <https://developer.apple.com/documentation/usernotifications>

Foundational papers:

- **W. Diffie & M. Hellman**, *New Directions in Cryptography*, IEEE Trans.
  Information Theory, 1976. <https://doi.org/10.1109/TIT.1976.1055638>
- **D. J. Bernstein**, *Curve25519: New Diffie-Hellman Speed Records*, PKC 2006.
  <https://cr.yp.to/ecdh.html>
- **D. J. Bernstein, N. Duif, T. Lange, P. Schwabe, B.-Y. Yang**, *High-speed
  high-security signatures* (Ed25519), 2012. <https://ed25519.cr.yp.to/>
- **P. Rogaway**, *Authenticated-Encryption with Associated-Data* (AEAD), CCS 2002.
  <https://web.cs.ucdavis.edu/~rogaway/papers/ad.html>
- **K. Cohn-Gordon, C. Cremers, B. Dowling, L. Garratt, D. Stebila**, *A Formal
  Security Analysis of the Signal Messaging Protocol*, EuroS&P 2017.
  <https://eprint.iacr.org/2016/1013>
- **K. Cohn-Gordon, C. Cremers, L. Garratt**, *On Post-Compromise Security*, IEEE
  CSF 2016. <https://eprint.iacr.org/2016/221>

*The diagrams are Excalidraw scenes in `docs/diagrams/`, written by
`scripts/diagrams/build.py` and exported as SVGs with titles and descriptions for
screen readers. Their colors distinguish private state (red), public material
(green), and untrusted infrastructure (gray).*

[fips203]: https://csrc.nist.gov/pubs/fips/203/final
[appsec]: https://support.apple.com/guide/security/welcome/web
[apns]: https://developer.apple.com/documentation/usernotifications
[signalanalysis]: https://eprint.iacr.org/2016/1013
