# How Pigeon Works

This is a thorough tour of how Pigeon keeps your messages private.

For the precise, audit-oriented treatment, read the
[Security Model](SECURITY_MODEL.md).

---

## The one big idea: end-to-end encryption

Put a message in a steel box, lock it, hand it to a courier. The courier carries
it across town to your friend, who has the only key that opens it. The courier
never sees inside — and it doesn't matter if the courier is nosy, hacked, or
secretly hostile.

That's **end-to-end encryption (E2EE)**: a message is locked on *your* device and
unlocked only on your friend's. Everything in between is an untrusted courier
moving a box it can't open. Pigeon has several couriers — Bluetooth, Wi-Fi,
internet relays — and the crucial design choice is that **the lock is identical
regardless of courier.** The rest of this document explains (1) what the lock is
made of and (2) how two phones agree on a key that *only they* know, over a
channel that someone may be watching.

---

## Building block 1 — Two kinds of keys

### Symmetric keys (one shared secret)

The simplest encryption uses **one** secret key to both lock and unlock, like a
physical key that works in both directions. This is **symmetric** encryption.
Every chat, direct or group, uses **AES-256**, the Advanced Encryption Standard
at its 256-bit key size ([FIPS 197][fips197]), as MLS suite `0x0051` specifies.

But a cipher alone only hides content; it doesn't stop tampering. Every secret
Pigeon stores or sends is therefore **authenticated** too:

- **Confidentiality:** without the key, the ciphertext is indistinguishable from
  random noise.
- **Integrity/authenticity:** if anyone flips even one bit, decryption *fails
  loudly* rather than returning garbage — you cannot tamper undetected.

Standard constructions provide that second guarantee. Chat messages and
at-rest storage on the device both use **AES-256-GCM**, a single-pass **AEAD** mode —
*Authenticated Encryption with Associated Data* ([Rogaway 2002][aead]) — that
locks content and authenticity together in one operation.

The catch: symmetric encryption needs both parties to already share the secret
key. Which raises the central question of all messaging crypto — *how do two
phones agree on a shared secret without ever transmitting it?* That needs the
second kind of key.

### Asymmetric keys (a public/private pair)

In **public-key** (asymmetric) cryptography, each device has a **key pair**: a
**public key** safe to hand to anyone, and a **private key** that never leaves the
device. They're linked by a mathematical "trapdoor" — easy to compute one way,
infeasible to reverse. This idea was introduced by Diffie and Hellman in 1976
([New Directions in Cryptography][dh76]).

Classical key pairs live on elliptic curves such as **Curve25519**, designed
by Daniel Bernstein for speed and to avoid the subtle implementation pitfalls
of older curves ([Bernstein 2006][curve25519]). A large quantum computer could
break them, so Pigeon's chats use post-quantum schemes for the same two roles,
each with its own key:

- **Key agreement.** The classical scheme is **X25519** (Diffie–Hellman on
  Curve25519, [RFC 7748][rfc7748]). Pigeon's chats use **ML-KEM-768**
  ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)), a key encapsulation
  scheme, inside MLS (Step 2).
- **Digital signatures.** The classical scheme is **Ed25519**
  ([RFC 8032][rfc8032], paper: [Bernstein et al. 2012][ed25519]). Pigeon's
  long-term **root identity key**, the root of who you are, is **ML-DSA-65**
  ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)).

> **Why two keys, not one?** Signing and key agreement are different jobs with
> different math, and good hygiene keeps them on separate keys. Your root key
> *signs* (proves "this came from me") while ML-KEM keys *agree on secrets*
> (used to derive shared keys). Pigeon keeps the root seed in the Keychain, not
> the Secure Enclave, because the seed has to reach the messaging core and a
> phone-to-phone move; see the [Security Model](SECURITY_MODEL.md) §4.

The two operations public keys enable:

1. **Signatures.** You stamp data with your **private** signing key; anyone checks
   the stamp with your **public** key and learns it genuinely came from you and
   wasn't altered. Forging a stamp without the private key is infeasible.
2. **Key agreement (Diffie–Hellman).** Two parties combine *their own private key*
   with *the other's public key* and independently arrive at the **same** shared
   secret — without that secret ever crossing the wire (mechanism below).

On every diagram in this doc, red identifies private cryptographic state. The
long-term signing keys live in the Keychain; sealed core checkpoints contain
MLS state under the presence-gated vault key. None of it leaves
the device in plaintext.

### Hashes and key derivation

Two more tools appear throughout:

- A **cryptographic hash** turns any input into a fixed-size fingerprint that's
  infeasible to reverse or to collide. Pigeon uses the SHA-2 family
  ([SHA-256/SHA-384/SHA-512][fips180]). Your **member id**, which names you to
  your contacts, is the SHA-384 hash of your root public key under the label
  `pigeon.mls.member-id.v1`. Your relay **mailbox address** is the SHA-256 hash
  of the same key under `pigeon/mailbox-address/v1`.
- A **KDF** (key derivation function) stretches and mixes secret material into
  fresh keys with clean separation between uses. Pigeon uses **HKDF**
  ([RFC 5869][rfc5869]) and per-message hashing, which is what lets MLS
  (below) mint a new key for every message.

---

## Building block 2 — Diffie–Hellman, the "agree on a secret in public" trick

How can two phones end up with the same secret when an eavesdropper sees
everything they exchange?

> **The paint intuition.** You and a friend publicly agree on a common paint
> color. Each secretly picks a private color and mixes it into the common one,
> then you swap the *mixtures* in the open. Each of you mixes your own secret into
> what you received. You both reach the *same* final blend — yet a watcher who saw
> only the common color and the two mixtures can't separate them back out.

Digitally, "mixing" is multiplying points on Curve25519, and "un-mixing" is the
**elliptic-curve discrete logarithm problem**, believed infeasible at this key
size. Concretely (**X25519**, [RFC 7748][rfc7748]): Alice has private `a`/public
`A`, Bob has `b`/`B`. Alice computes `a·B`, Bob computes `b·A`, and the curve math
makes both equal `a·b·G` — the shared secret. The private keys `a` and `b` never
leave their devices; only the public points `A` and `B` are sent. This
operation is called **ECDH**. Pigeon's chats get the same result from
ML-KEM-768 instead: the sender makes a fresh secret and locks it to the
recipient's public key, and only the recipient's private key can unlock it.
Unlike ECDH, ML-KEM is designed to resist attack by a quantum computer.

---

## Step 1 — Becoming contacts, nearby or remote

![Becoming contacts: each phone derives a public card from its root key, and both show the same safety number](diagrams/pigeon_01_identity.svg)

*Two phones generate keys, exchange public ContactCards by QR or contact link,
and verify a safety number.*

Pigeon has no accounts, phone numbers, or central directory. **You are your key
pair**, named by your member id. Nearby contacts can scan QR codes. People
anywhere in the world can exchange `https://pigeonwire.app/contact` links through a channel
they already use; the link contains the same public card and Pigeon clearly marks
that contact as not verified in person.

1. **Each phone generates its keys** on first launch, including a long-term
   **root identity key** (ML-DSA-65, a post-quantum signature scheme,
   [FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)). Its private half
   lives in the **Keychain**. MLS state lives in the atomically persisted,
   encrypted core checkpoint (details in
   [Where the secrets live](DELIVERY_AND_PRIVACY.md#where-the-secrets-live)).
2. **You exchange a ContactCard** by scanning each other's QR codes or sharing
   contact links. The root public key is 1,952 bytes, too big for a QR code, so
   the card carries your **member id** instead: a 48-byte SHA-384 hash of that
   key. The card also holds your relay mailbox address, a display name, and up
   to four relay addresses, 132 bytes in a typical card. It's all public — safe
   even if photographed or forwarded. The card is not signed: the member id is
   the commitment, and Step 2 checks the real key against it.
3. **You compare a safety number.** Pigeon derives one 60-digit number from
   *both* member ids — identical on both phones — and you confirm they match in
   person or over a trusted channel. Until this happens, a remotely imported
   contact remains visibly unverified. This mirrors Signal's "safety number"
   design ([Signal][safetynum]). Pigeon computes each half by iterated SHA-512
   hashing over one member id and orders the halves by member id, so the result
   is the same on both devices and grinding a collision is expensive.

Why step 3 is the linchpin:

> **The man-in-the-middle (MITM) attack it stops.** Picture an adversary who can
> intercept and relay your traffic, handing each of you *their* key while
> impersonating the other. They could then sit invisibly between you and read
> everything. The defense isn't math alone — it's *human verification*: the safety
> number is computed from the member ids each phone holds, and Step 2 checks
> those against the real keys, so an injected key changes it. Comparing it
> while looking at your actual friend is what anchors the cryptography to a
> real person. (Authenticated key exchange formalizes exactly
> this guarantee; see the Signal protocol analysis, [Cohn-Gordon et al.
> 2017][signalanalysis].)

After this, your friend is a **verified contact**, permanently.

---

## Step 2 — Opening a chat: a two-member MLS group

Now both phones must derive a shared secret *and* each confirm **who** the other
is. Pigeon runs every chat, including a 1:1 chat, as a group in the IETF
**Messaging Layer Security** protocol ([MLS, RFC 9420][rfc9420]), implemented by
OpenMLS inside `pigeon-core`. A 1:1 chat is a group of exactly two. Pigeon does
**not** re-implement MLS or its key math. It adds one check of its own: the
member-id check at the end.

The card cannot carry the keys MLS needs, so opening a chat takes one round
trip. Say Alice scanned Bob's card:

![Opening a chat: KeyPackage, Welcome, and the member-id check](diagrams/pigeon_02_open_chat.svg)

1. Alice's phone makes a **KeyPackage**: a signed bundle of her public keys,
   including her root key, that names Bob's member id as the one peer it is for.
   It sends the KeyPackage to Bob's mailbox over Bluetooth, or to every relay on
   Bob's card, so one relay being down does not hold up first contact.
2. Bob's phone checks the KeyPackage names him, creates the two-member group,
   and replies with a **Welcome**: the group's secrets, locked to Alice's
   KeyPackage with ML-KEM-768.
3. Alice's phone opens the Welcome and runs the **member-id check**: Bob's root
   key in the group must hash to the member id on the card she scanned. A
   Welcome from anyone else is refused.

If Alice is a stranger to Bob, she shows up as a message request. Bob's phone
still answers with the Welcome, so the chat is ready if he accepts. That answer
tells Alice his phone is online.

Anything Alice writes before the Welcome arrives waits, sealed, on her phone and
goes out as soon as it does. This staples the encrypted chat to the specific
human you checked, so "encrypted" also means "encrypted *to the right person*."
The precise rules, including replays and re-adding a contact, are in the
[Security Model](SECURITY_MODEL.md) §5.7.

---

## Step 3 — Every message its own key

The group secret is not used to encrypt messages directly. MLS derives a fresh
**message key** for every message from a one-way chain, and each key is
*deleted right after use*. Because the chain only moves forward, knowing a
current key tells you nothing about earlier ones.

That gives **forward secrecy**: past messages stay confidential even if the
device is later compromised, because their keys were already destroyed. (The
general principle dates to the authenticated-key-exchange literature; see
[Cohn-Gordon et al. 2017][signalanalysis].)

A 1:1 chat never commits after it opens, so it does not get
**post-compromise security** ("self-healing",
[Cohn-Gordon, Cremers & Garratt 2016][pcs]) until it is replaced: someone who
copies a phone's chat state can read later messages in that chat. A chat is
replaced when either side removes and re-adds the other, or loses its chat
state, and sends a fresh KeyPackage. A group chat heals as its members' commits
refresh their keys.

> **The recipient must be online once.** Opening a chat needs Bob's phone to
> answer Alice's KeyPackage with a Welcome. After that, neither phone needs the
> other awake: messages wait in a relay mailbox or travel over Bluetooth until
> the recipient comes online.

---

## Step 4 — Group chats with MLS

Group chats use the same MLS protocol as 1:1 chats, with up to 128 members. MLS
maintains a shared group key schedule while updating membership in logarithmic
rather than linear work. Swift, the FFI, the
relay, and transports handle typed commands, public policy, and opaque
ciphertext; they never manipulate MLS secrets.

![Group chats on the group relay: register, Welcome drop, authenticate, append and fetch](diagrams/pigeon_06_group_relay.svg)

The owner selects one configured relay for the group. That deployment exposes
both the ciphertext mailbox and the MLS coordinator. The coordinator serializes
concurrent membership and policy commits and signs its receipts, but it is not a
group authority: every client verifies the receipt, the MLS commit, and Pigeon's
authenticated policy before changing state. It has no plaintext or group keys.
After creation, the owner can be offline. An admin invites a contact inside
their 1:1 chat: the admin asks for the contact's join material, the contact
sends it back, and once the add commit lands the admin sends a small notice
that says where the group's Welcome is stored on the relay. People who are not
contacts join through an [invite link](#invite-links). The selected relay
completes coordination.
An ordinary member's signed MLS self-remove proposal travels inside the group:
it is an entry on the group relay, so every admin reads it and any online one
can submit the canonical removal without waiting for the owner. The member
needs no 1:1 chat with an admin. A proposal is bound to its epoch, so a leave
still pending when the group moves to a new epoch is proposed again.

Pigeon groups have these product rules:

- 1–128 members, with mutable membership.
- A permanent owner who cannot be demoted or removed. Admins can add/remove
  members and promote/demote other admins; no admin can demote themself.
- Members other than the owner can leave at any time; an online admin commits
  the leave.
  The owner can permanently dissolve the group. Nobody can post after that, but
  the relay keeps the group readable for a while (30 days by default) so members
  who were offline still learn it ended.
- Only the owner can change the shared name or selected relay. Group traffic
  uses the selected relay; local mesh remains available for pairwise chats.
- Membership and policy changes appear as status entries in the conversation,
  while verification failures appear as prominent security warnings.
- "Delivered to" counts arrive in batches: each phone waits a few seconds (longer
  in bigger groups) and then confirms everything it received in one encrypted
  receipt, so a busy group doesn't flood its relay mailbox.

![Epochs bound who can read what: new members cannot read earlier epochs, removed members cannot read later ones](diagrams/pigeon_07_group_epochs.svg)

MLS advances the group to a new **epoch** after membership changes. A new member
receives the current epoch secrets, not the keys for earlier messages. A removed
or departed member does not receive later epoch secrets. Pigeon therefore shows
new members only messages sent after they joined; the relay cannot bridge that
cryptographic boundary.

Application messages are encrypted once for the MLS group and uploaded to the
group mailbox. This avoids pairwise fan-out for ordinary group traffic. Only the
invitation steps for a contact travel in 1:1 chats, because a new member cannot
authenticate to the group mailbox until it joins. Leaving does not use 1:1
chats.

Each client persists two independent relay cursors: the group-message cursor and
the signed coordinator receipt sequence. A relay wake schedules both drains, and
bounded fetches continue until empty. An authenticated but invalid coordinator
entry is recorded as a security warning and its receipt is durably consumed, so
one bad entry cannot permanently block later valid commits.

Owner dissolution installs a terminal relay tombstone. It immediately disables
new appends and policy changes, while retaining read authentication and the
terminal coordinator commit for one relay TTL so offline members can still learn
that the group ended. The relay then reclaims the tombstoned group.

### Invite links

![Joining by invite link through a sealed invite inbox on the group relay](diagrams/pigeon_08_invite_link.svg)

An admin can share a group as a link or QR code. Nobody needs a Pigeon account
to use one. The link's URL fragment carries a random bearer secret, the group
and relay locator, the coordinator public key, the mode, an expiry, and the
ML-KEM-768 public key of a short-lived inbox made for this invite. A browser does
not send a URL fragment to a server, so the bearer secret stays out of ordinary
HTTP requests. The link holds no admin's long-term identity, and the invite
inbox's private key stays in the admin's encrypted core checkpoint until the
invite is revoked or expires.

The joiner's app makes a throwaway inbox key of its own for replies. It seals a
request to the invite's key with HPKE ([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180))
and deposits it in an invite inbox on the group's relay.
Inside the ciphertext are the joiner's root-signed intent, a fresh request ID,
and a reply address. The two apps then exchange the join request and the
joiner's root-bound MLS join material, each sealed the same way. The relay
sees only pseudonymous inbox keys and opaque bytes, so it cannot read or
approve the request or link it to either person's identity.

The request waits until an admin's app connects to the inbox. A public invite
is accepted automatically while it is current and the group has fewer than 128
members. A private invite asks the admin to approve each request. The admin's
app then runs the ordinary MLS Add, and coordinator receipts order joins that
race each other. As for every add, the admin leaves the Welcome once on the
group relay under a random locator, since a Welcome is too large for a mailbox
once a group has a dozen members. The admin sends the joiner only that locator
and the Welcome's hash, sealed to its reply inbox; the joiner fetches the
Welcome with it and checks the hash. Declining, expiry, revocation, removal of the
issuing admin, or a full group stops further joins from that link. Revoking a
link does not remove people who already joined. The joiner's app shows the
request as pending, approved, rejected, expired, or full, and shows membership
only after it validates the Welcome, the group policy, and the coordinator key.

### Coordinator and relay recovery

If the selected coordinator can no longer make progress, any current admin can
propose a replacement relay deployment. Recovery does not create a new group or
make the initiating admin an authority. The proposal binds the last accepted
epoch, policy and roster hashes, coordinator receipt head, replacement URL and
coordinator key, and the exact next capability set.

![Replacing a stuck coordinator with an admin-endorsed recovery commit](diagrams/pigeon_09_recovery.svg)

A strict majority of current non-owner admins must endorse that exact proposal.
When there are no delegated admins, the permanent owner is the sole recovery
signer. The replacement deployment registers rotated capabilities and orders one
recovery commit; each client verifies the recovery certificate, signed receipt,
MLS commit, and unchanged policy fields before switching. Recovery controls are
MLS-encrypted once and carried by the existing group mailbox. Group traffic does
not use the local mesh, so if that relay cannot reach quorum members and the
remaining roster, recovery waits rather than
resetting identity state or exposing the control data.

Continue with [delivery, notifications, attacker limits, and references](DELIVERY_AND_PRIVACY.md).

[aead]: https://web.cs.ucdavis.edu/~rogaway/papers/ad.html
[curve25519]: https://cr.yp.to/ecdh.html
[dh76]: https://doi.org/10.1109/TIT.1976.1055638
[ed25519]: https://ed25519.cr.yp.to/
[fips180]: https://csrc.nist.gov/pubs/fips/180-4/upd1/final
[fips197]: https://csrc.nist.gov/pubs/fips/197/final
[pcs]: https://eprint.iacr.org/2016/221
[rfc5869]: https://www.rfc-editor.org/rfc/rfc5869
[rfc7748]: https://www.rfc-editor.org/rfc/rfc7748
[rfc8032]: https://www.rfc-editor.org/rfc/rfc8032
[rfc9420]: https://www.rfc-editor.org/rfc/rfc9420
[safetynum]: https://support.signal.org/hc/en-us/articles/360007060632
[signalanalysis]: https://eprint.iacr.org/2016/1013
