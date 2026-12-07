# Delivery and privacy

[How Pigeon works](HOW_IT_WORKS.md) covers keys, trust, opening a chat, and
groups. This page covers how the encrypted message travels, how a locked phone
receives it, and what an attacker can still learn.

## Step 8. The couriers

Everything on the previous page produces **ciphertext**, the locked box. It
travels over whatever connection is available. Several transports can run at
once, and none of them can read the box.

![One lock, three couriers: Bluetooth LE mesh, local Wi-Fi, and a relay mailbox](diagrams/pigeon_03_transports.svg)

### Bluetooth LE mesh, when you're nearby

In range, two phones talk directly with no internet connection or account. If a
peer is just out of range, nearby Pigeon devices forward the still-locked box.
That forwarding is the **mesh**. Each hop sees only ciphertext and a small
amount of routing metadata. The mesh works without the internet, for example on
a plane, at a protest, or during an outage.

### Local Wi-Fi, for more bandwidth

Devices on the same network can use this transport. The encryption is the same
as over Bluetooth, and only the link changes. The network carries only
ciphertext.

### Relay, when you're far apart

![The relay mailbox: challenge-response to read, deposit, store, deliver, and delete after acknowledgement](diagrams/pigeon_04_relay.svg)

*A blind mailbox. It stores opaque ciphertext addressed by a hash of a public
key, and never sees content or private keys.*

Two phones on different networks, such as two phones on cellular, usually can't
connect directly. Behind NAT, a phone can dial out but can't be dialed. They
need a meeting point on the internet that both can reach. Pigeon's is a
**relay**, a **zero-knowledge** mailbox that does as little as possible. You
don't have to trust it, for these reasons:

- **Your mailbox address is a hash of your public key.** It is the SHA-256 of
  `pigeon/mailbox-address/v1` and your ML-DSA-65 root public key, 32 bytes. To
  read the mailbox, you prove you own it by **challenge and response**. The
  relay sends a random 32-byte nonce. You send your public key and an ML-DSA-65
  signature over `pigeon/mailbox-challenge/v1` and the nonce, made with your
  **private** key, which never leaves the phone. The relay checks that the key
  hashes to the address and then verifies the signature. The relay only ever
  learns public keys.
- Anyone can **drop off** a locked box for your mailbox. The relay **stores and
  forwards** it for up to 30 days until you fetch it, and deletes it once your
  phone acknowledges it. Pigeon drops each 1:1 message, and the first
  KeyPackage, at every relay on the contact's card, so one relay being down does
  not hold up the chat.
- The relay **never** sees plaintext, holds no message keys, and cannot forge a
  message. The only key it holds is its own group coordinator signing key, which
  signs the receipts that order group commits. The official relay also holds
  the APNs key it sends pushes with. MLS guarantees integrity and authenticity end to end, because every
  message is encrypted with AES-256-GCM and signed with the sender's ML-DSA-65
  leaf key.

A relay *can* observe **metadata**, such as that some ciphertext was deposited for some
mailbox address, its size, and its timing. A 1:1 message is **sealed** once
your contact's app has said it can open sealed messages: the relay sees who it
is for, but not who sent it or which chat it belongs to. Adding a contact
still shows the relay both of you, and the relay still sees your IP address.
That is why relays are **on by default but can be turned off**, and
**federated**. Anyone can run one, you choose which ones you use, and you can
host your own. Reducing this metadata further, with padding or optional Tor,
is on the [Roadmap](ROADMAP.md).

### Quiet and live delivery

Not every message needs a push or a 30-day stay on the relay. Each item a
phone sends tells the relay how to carry it
([ADR 0014](adr/0014-message-changes-and-presence-ride-in-mls.md)):

| Item | Relay stores it | Relay sends a push |
| --- | --- | --- |
| Texts, reactions, photos, and everything else | Yes | Yes |
| Edits, deletes for everyone, and read receipts (quiet) | Yes | No |
| Typing indicators (live) | No | No |

The relay hands a live item only to the recipient's connections that are open
at that moment, and drops it otherwise. It gives the sender the same answer
either way, so a sender can't use typing to learn whether you are online. Each
connection may send 20 live items every 10 seconds.

The relay sees which class an item asked for. A quiet item is probably an
edit, a delete, or a read receipt, and a live one is probably typing. The relay
never sees what the item says or which message it changes. Quiet and live
delivery need relay 0.8.0 or newer. With an older relay, quiet items travel as
ordinary messages and typing is not sent.

### Changing relays

![Changing relays: your new card goes to each contact inside the encrypted chat](diagrams/pigeon_10_relay_move.svg)

When you change relays, Pigeon sends your new card to each contact inside the
encrypted chat. A contact's app accepts it only if it names you. It takes the
new relays and keeps your name and verification. Your phone, including its
notification extension, keeps reading the old relay until every contact has the
card and that relay is empty, or for 30 days at most. If the app quits before
every contact has the card, it finishes on the next launch without sending
anyone the card twice.

### Photos, videos, and files on the relay

An attachment's encrypted pieces go to a relay the recipient already uses: the
recipient's own relay in a 1:1 chat, or the group's relay. The recipient never
connects anywhere new to fetch them. A 1:1 sender stays anonymous, as it does
for a message. A group sender proves it can post to the group.

The relay sees how many pieces were stored for a mailbox or a group, each
piece's padded size, and when they were stored and fetched. It never sees the
file, its name, its type, or the key. It deletes each piece after every
intended reader has had three tries to fetch it, or after 30 days. Nearby links carry the
message and its preview image; the full photo or file needs a relay.

On the phone, received media is encrypted under the same key as your messages
and saved so it still lands while the phone is locked. It reaches your photo
library only if you save it there.

---

## Step 9. Notifications that reveal nothing

A locked phone is the hard case. To decrypt, Pigeon must open its message store
on the phone, which needs Face ID or your passcode. You can't use Face ID while
the phone is asleep in your pocket.

### Notify now, decrypt at unlock

![Receiving while locked: the running app, a locked relaunch, and a push wake-up](diagrams/pigeon_05_locked_delivery.svg)

*A running app saves normally after the screen locks. A cold background
relaunch holds ciphertext without acknowledging it until the vault can open.*

Receiving while locked is always on. There is no setting for it
([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)).

1. If Pigeon was already running when the screen locked, its vault key is still
   in memory. Pigeon decrypts, records, and saves atomically as usual, in a file
   protection class that can be written after the first unlock since boot
   ([Apple Platform Security][appsec]). Only then does it acknowledge the relay.
2. If iOS launches Pigeon in the background while the phone is locked, the vault
   key is unavailable, because it needs Face ID or your passcode. Pigeon holds
   the locked box in memory and posts a **content-free** alert that says only
   "New message", with no sender and no preview. It does not acknowledge the
   relay, so the relay keeps its copy for redelivery.
3. On unlock, the vault opens. Pigeon decrypts and saves the held box, then
   acknowledges it.

Pigeon acknowledges a message it can never open as soon as it rejects it, so
the relay deletes it. Such a message has a bad signature or malformed bytes, is
a replay, or comes from a stranger with no contact card. If Pigeon kept it, it
would sit in your mailbox until it expired, and enough of them would fill the
mailbox's queue and turn away real mail. A failure on your own phone, such as
storage that can't be written, leaves the copy on the relay for a retry. So does
a 1:1 message the chat can't apply yet because it already holds as many messages
from a later MLS epoch as it can.

> The notification reveals nothing about who messaged you or what they said.
> This is a deliberate lock-screen privacy choice.

### Muted chats

You can mute a chat for an hour, eight hours, a week, or until you unmute it.
The setting stays in the encrypted store on your phone; no relay learns it.
While Pigeon runs, a muted chat makes no sound and shows no banner, and its
unread count still grows. While Pigeon is not running, the phone shows the
relay's generic alert for any message, muted or not, because the notification
extension never decrypts and so cannot tell which chat a message is for
([ADR 0012](adr/0012-muting-a-chat-is-local-and-the-locked-alert-stays-generic.md)).

While Pigeon is open and unlocked, it shows its own banner with the sender and
text and hides the relay's alert, so each message alerts once.

### Push wake-ups through APNs

iOS suspends a backgrounded app after a while. To deliver reliably hours later,
Pigeon uses Apple Push Notification service (**APNs**,
[Apple developer docs][apns]) only as a doorbell. The push wakes the phone, and
the message itself never travels through Apple.

- Push wake-ups are **on by default and can be turned off**. When they are on,
  your phone registers an opaque APNs token with each of your own relays during
  the mailbox challenge. Only the app's publisher can push to the app, so only
  Pigeon's **official** relay has an APNs gateway. Other relays refuse the
  registration, and the app ignores the refusal. Turning push off, or getting a
  new token, removes the old token from each of your relays, even one that was
  offline at the time.
- When an ordinary box arrives, the relay asks APNs to send a
  **content-free** alert. Quiet and live items never cause a push.
  Pigeon's notification service extension runs on it, even while the phone is
  locked. It signs the relay's challenge, copies each still-locked box into a
  spool on the phone, and only then tells the relay to delete its copy. The
  extension never decrypts and never touches MLS state. After you unlock, the
  app opens the spooled boxes through the same path as live delivery. If the
  extension can't run, because there is no network or the phone hasn't been
  unlocked since it started, the alert still shows and the relay keeps the box.
- Apple and the gateway see a **token, timing, and a blank wake**, never your
  message.

This costs a little metadata, that something woke this device, in exchange for
reliable notifications. You can turn it off in settings. Confidentiality stays
end to end.

---

## What an attacker can and can't do

Someone watching the network, a malicious or hacked relay, or your phone company
**cannot**:

- read your messages, because they only ever hold authenticated ciphertext
  (AES-256-GCM under keys agreed with ML-KEM-768, [FIPS 203][fips203]).
- impersonate a contact you verified in person, because the safety number and
  the member-id check expose a substituted key.
- recover past messages from a key stolen later, because MLS already deleted the
  old keys (forward secrecy, [Cohn-Gordon et al. 2017][signalanalysis]).

They **can** still learn some things:

- A **relay** sees metadata, such as that ciphertext moved for some mailbox
  address, its size, and its timing. Relay delivery is on by default and can be turned off in
  settings.
- A **relay** also sees whether an item is quiet or live, which hints that it
  is a receipt, an edit, a delete, or typing.
- A **website** you link to sees your phone's IP address once, when your phone
  builds the link preview. Turning off **Link Previews** stops this. The
  person you message never loads the link.
- Over **Bluetooth**, nearby devices can detect that a Pigeon device is present.
- If someone takes your phone while it is **unlocked**, your messages are
  exposed. No app can protect an unlocked phone in someone else's hand.

**Pigeon has not been audited.** Its building blocks (CryptoKit, MLS through
OpenMLS, ML-KEM-768, and ML-DSA-65) are standardized. The MLS post-quantum
ciphersuite code points are still provisional, and the Rust ML-DSA-65
implementation (RustCrypto `ml-dsa`) has not been audited. The way Pigeon
combines them, and the code around them, has not had an independent security
audit and must not be treated as proven secure. See the
[Security Model](SECURITY_MODEL.md) and the [Roadmap](ROADMAP.md).

---

## Where the secrets live

- Long-term and purpose-scoped **ML-DSA-65 identity keys** live in the iPhone
  **Keychain**, marked this-device-only. They never sync to iCloud and are never
  included in backups. An explicit move between two unlocked phones can transfer
  them over a locally authenticated, encrypted channel. The old phone retires
  its identity before the new phone activates it.
- The root identity key, which also signs the relay's mailbox challenge, always
  uses `AfterFirstUnlock`, so locked delivery works
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)). MLS signing,
  group capability, and recovery keys always use `WhenUnlocked`. A process that
  loaded them while the phone was unlocked can keep them in memory, but a cold
  launch while locked cannot read them ([Apple Platform Security][appsec]).
- **MLS state** lives in `pigeon-core`'s checkpoint, which is saved atomically.
  The checkpoint and the message store are encrypted under a vault key that
  needs **Face ID or your passcode**, so a cold background launch can't open
  them while the phone is locked. A process that was already running keeps the
  vault key in memory and can save safely after the screen locks.
- **No private key or message key is ever sent to a server.** Servers handle
  locked boxes and public keys only.

To sum up, you exchange cards once and compare the safety number. Your phones
agree on a secret no one else can compute, with an MLS KeyPackage answered by a
Welcome under ML-KEM-768. The member-id check confirms who you're talking to.
Every message gets its own key, which MLS deletes after use. Any courier can
carry the locked box, because none of them has the key to open it.

---

## References

Standards and specifications:

- **RFC 9420**, *The Messaging Layer Security (MLS) Protocol*.
  <https://www.rfc-editor.org/rfc/rfc9420>
- **FIPS 203**, *Module-Lattice-Based Key-Encapsulation Mechanism Standard*
  (ML-KEM). <https://csrc.nist.gov/pubs/fips/203/final>
- **FIPS 204**, *Module-Lattice-Based Digital Signature Standard* (ML-DSA).
  <https://csrc.nist.gov/pubs/fips/204/final>
- **draft-ietf-mls-pq-ciphersuites**, post-quantum MLS ciphersuites, including
  `0x0051`. <https://datatracker.ietf.org/doc/draft-ietf-mls-pq-ciphersuites/>
- **RFC 9180**, *Hybrid Public Key Encryption (HPKE)*.
  <https://www.rfc-editor.org/rfc/rfc9180>
- **RFC 7748**, *Elliptic Curves for Security*. X25519, the classical key
  agreement Pigeon replaced. <https://www.rfc-editor.org/rfc/rfc7748>
- **RFC 8032**, *Edwards-Curve Digital Signature Algorithm (EdDSA)*. Ed25519,
  the classical signature Pigeon replaced. <https://www.rfc-editor.org/rfc/rfc8032>
- **FIPS 197**, *Advanced Encryption Standard (AES)*.
  <https://csrc.nist.gov/pubs/fips/197/final>
- **NIST SP 800-38D**, *Galois/Counter Mode (GCM) and GMAC*, the AEAD mode for
  messages and stored data. <https://csrc.nist.gov/pubs/sp/800/38/d/final>
- **RFC 5869**, *HMAC-based Key Derivation Function (HKDF)*.
  <https://www.rfc-editor.org/rfc/rfc5869>
- **FIPS 180-4**, *Secure Hash Standard* (SHA-256, SHA-384, SHA-512).
  <https://csrc.nist.gov/pubs/fips/180-4/upd1/final>
- **Signal safety numbers**, Signal Support.
  <https://support.signal.org/hc/en-us/articles/360007060632>
- **Apple Platform Security**, Keychain data protection classes and APNs.
  <https://support.apple.com/guide/security/welcome/web>
- **Apple Push Notification service (APNs)**, Apple developer documentation.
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
`scripts/diagrams/build.py` and exported as SVGs with titles and descriptions
for screen readers. Their colors distinguish private state (red), public
material (green), and untrusted infrastructure (gray).*

[fips203]: https://csrc.nist.gov/pubs/fips/203/final
[appsec]: https://support.apple.com/guide/security/welcome/web
[apns]: https://developer.apple.com/documentation/usernotifications
[signalanalysis]: https://eprint.iacr.org/2016/1013
