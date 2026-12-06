# How Pigeon works

This page explains how Pigeon keeps your messages private. The
[Security Model](SECURITY_MODEL.md) has the precise version for auditors.

---

## End-to-end encryption

Put a message in a steel box, lock it, and hand it to a courier. The courier
carries it across town to your friend, who has the only key that opens it. The
courier never sees inside, so it doesn't matter whether the courier is nosy,
hacked, or hostile.

That is **end-to-end encryption (E2EE)**. A message is locked on your device and
unlocked only on your friend's. Everything in between is an untrusted courier
moving a box it can't open. Pigeon has several couriers: Bluetooth, Wi-Fi, and
internet relays. The lock is the same whichever courier carries the box. The
rest of this page explains what the lock is made of, and how two phones agree on
a key that only they know over a channel someone may be watching.

---

## Two kinds of keys

### Symmetric keys

The simplest encryption uses one secret key to both lock and unlock, like a
physical key that works in both directions. This is **symmetric** encryption.
Every chat, 1:1 or group, uses **AES-256**, the Advanced Encryption Standard at
its 256-bit key size ([FIPS 197][fips197]), as MLS suite `0x0051` specifies.

A cipher alone hides content but doesn't stop tampering. So every secret Pigeon
stores or sends is also **authenticated**:

- **Confidentiality.** Without the key, the ciphertext looks like random noise.
- **Integrity and authenticity.** If anyone flips one bit, decryption fails
  instead of returning garbage, so tampering is always detected.

Chat messages and the data stored on the device both use **AES-256-GCM**. It is
an **AEAD** mode, *Authenticated Encryption with Associated Data*
([Rogaway 2002][aead]), which locks content and authenticity together in one
pass.

Symmetric encryption needs both parties to share the secret key already. That
raises the central question of messaging cryptography. How do two phones agree
on a shared secret without ever sending it? The answer needs the second kind of
key.

### Asymmetric keys

In **public-key** (asymmetric) cryptography, each device has a **key pair**. The
**public key** is safe to give to anyone. The **private key** never leaves the
device. The two are linked by a mathematical trapdoor that is easy to compute one
way and infeasible to reverse. Diffie and Hellman introduced the idea in 1976
([New Directions in Cryptography][dh76]).

Classical key pairs live on elliptic curves such as **Curve25519**, which Daniel
Bernstein designed for speed and to avoid implementation pitfalls of older
curves ([Bernstein 2006][curve25519]). A large quantum computer could break
them, so Pigeon's chats use post-quantum schemes for the same two jobs, each
with its own key:

- **Key agreement.** The classical scheme is **X25519**, Diffie-Hellman on
  Curve25519 ([RFC 7748][rfc7748]). Pigeon's chats use **ML-KEM-768**
  ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)), a key encapsulation
  scheme, inside MLS (Step 2).
- **Digital signatures.** The classical scheme is **Ed25519**
  ([RFC 8032][rfc8032] and [Bernstein et al. 2012][ed25519]). Pigeon's
  long-term **root identity key**, the root of who you are, is **ML-DSA-65**
  ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)).

> **Why two keys, not one?** Signing and key agreement are different jobs with
> different math, and keeping them on separate keys is standard practice. Your
> root key signs, which proves a message came from you. ML-KEM keys agree on
> secrets that shared keys are derived from. Pigeon keeps the root seed in the
> Keychain, not the Secure Enclave, because the seed has to reach the messaging
> core and move to a new phone. See the [Security Model](SECURITY_MODEL.md) §4.

Public keys make two operations possible:

1. **Signatures.** You sign data with your private signing key. Anyone can check
   the signature with your public key and learn that the data came from you and
   wasn't changed. Forging a signature without the private key is infeasible.
2. **Key agreement.** Two parties combine their own private key with the other's
   public key and each arrive at the same shared secret. The secret never
   crosses the wire. The next section shows how.

In every diagram on this page, red marks private cryptographic state. The
long-term signing keys live in the Keychain. Sealed core checkpoints hold MLS
state under the vault key, which needs Face ID or your passcode to open. None of
it leaves the device in plaintext.

### Hashes and key derivation

Two more tools appear throughout:

- A **cryptographic hash** turns any input into a fixed-size fingerprint that is
  infeasible to reverse or to collide. Pigeon uses the SHA-2 family
  ([SHA-256, SHA-384, and SHA-512][fips180]). Your **member id**, which names
  you to your contacts, is the SHA-384 hash of your root public key under the
  label `pigeon.mls.member-id.v1`. Your relay **mailbox address** is the SHA-256
  hash of the same key under `pigeon/mailbox-address/v1`.
- A **KDF** (key derivation function) mixes secret material into fresh keys and
  keeps each use separate. Pigeon uses **HKDF** ([RFC 5869][rfc5869]) and
  per-message hashing, which lets MLS make a new key for every message.

---

## Agreeing on a secret in public

How can two phones end up with the same secret when an eavesdropper sees
everything they exchange?

> **The paint analogy.** You and a friend publicly agree on a common paint
> color. Each of you secretly picks a private color and mixes it into the common
> one, and you swap the mixtures in the open. Each of you then mixes your own
> secret color into the mixture you received. You both reach the same final
> color. A watcher who saw only the common color and the two mixtures can't
> separate them back out.

In the classical version, mixing is multiplying points on Curve25519. Unmixing
is the **elliptic-curve discrete logarithm problem**, which is believed
infeasible at this key size. In **X25519** ([RFC 7748][rfc7748]), Alice has
private `a` and public `A`, and Bob has `b` and `B`. Alice computes `a·B`, Bob
computes `b·A`, and both equal `a·b·G`, the shared secret. The private keys `a`
and `b` never leave their devices. Only the public points `A` and `B` are sent.
This operation is called **ECDH**.

Pigeon's chats get the same result from ML-KEM-768. The sender makes a fresh
secret and locks it to the recipient's public key, and only the recipient's
private key can unlock it. Unlike ECDH, ML-KEM is designed to resist a quantum
computer.

---

## Step 1. Becoming contacts

![Becoming contacts: each phone derives a public card from its root key, and both show the same safety number](diagrams/pigeon_01_identity.svg)

*Two phones generate keys, exchange public contact cards by QR code or contact
link, and compare a safety number.*

Pigeon has no accounts, phone numbers, or central directory. **You are your key
pair**, named by your member id. People nearby can scan each other's QR codes.
People anywhere can exchange `https://pigeonwire.app/contact` links over a
channel they already use. The link carries the same public card, and Pigeon
marks that contact as not verified in person.

1. **Each phone generates its keys** on first launch, including a long-term
   **root identity key** (ML-DSA-65, a post-quantum signature scheme,
   [FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)). Its private half
   lives in the **Keychain**. MLS state lives in the encrypted core checkpoint,
   which is saved atomically. See
   [Where the secrets live](DELIVERY_AND_PRIVACY.md#where-the-secrets-live).
2. **You exchange a contact card** by scanning each other's QR codes or sharing
   contact links. The root public key is 1,952 bytes, too big for a QR code, so
   the card carries your **member id** instead, a 48-byte SHA-384 hash of that
   key. The card also holds your relay mailbox address, a display name, and up
   to four relay addresses. A typical card is 132 bytes. It is all public, so
   it is safe even if someone photographs or forwards it. The card is not
   signed. The member id commits to the key, and Step 2 checks the real key
   against it.
3. **You compare a safety number.** Pigeon derives one 60-digit number from
   both member ids. It is the same on both phones, and you confirm the two match
   in person or over a channel you trust. Until you do, a contact added from a
   link stays marked unverified. This follows Signal's safety number design
   ([Signal][safetynum]). Pigeon computes each 30-digit half by hashing one
   member id through SHA-512 5,200 times, and orders the halves by member id.
   So the number is the same on both devices, and searching for a colliding
   key is expensive.

Step 3 is what stops a **man-in-the-middle (MITM) attack**:

> An attacker who can intercept and relay your traffic could give each of you
> their own key while pretending to be the other. They could then sit between
> you and read everything. Math alone doesn't stop this. Human verification does.
> The safety number is computed from the member ids each phone holds, and Step 2
> checks those member ids against the real keys, so an injected key changes the
> number. Comparing it while you look at your actual friend ties the
> cryptography to a real person. Authenticated key exchange formalizes this
> guarantee; see the Signal protocol analysis, [Cohn-Gordon et al.
> 2017][signalanalysis].

After this, your friend is a **verified contact**.

---

## Step 2. Opening a chat as a two-member MLS group

Now both phones must derive a shared secret, and each must confirm who the
other is. Pigeon runs every chat, 1:1 or group, as a group in the IETF
**Messaging Layer Security** protocol ([MLS, RFC 9420][rfc9420]). OpenMLS runs
it inside `pigeon-core`. A 1:1 chat is a group of exactly two. Pigeon does
**not** implement MLS or its key math itself. It adds one check of its own, the
member-id check at the end.

The card can't carry the keys MLS needs, so opening a chat takes one round
trip. Say Alice scanned Bob's card:

![Opening a chat: KeyPackage, Welcome, and the member-id check](diagrams/pigeon_02_open_chat.svg)

1. Alice's phone makes a **KeyPackage**, a signed bundle of her public keys
   that includes her root key and names Bob's member id as its only peer. Her
   phone sends it to Bob's mailbox over Bluetooth, or to every relay on Bob's
   card, so one relay being down does not hold up first contact.
2. Bob's phone checks that the KeyPackage names him, creates the two-member
   group, and replies with a **Welcome**. The Welcome carries the group's
   secrets, locked to Alice's KeyPackage with ML-KEM-768.
3. Alice's phone opens the Welcome and runs the **member-id check**. Bob's root
   key in the group must hash to the member id on the card she scanned. Her
   phone refuses a Welcome from anyone else.

If Alice is a stranger to Bob, she shows up as a message request. Bob's phone
still answers with the Welcome, so the chat is ready if he accepts. That answer
tells Alice his phone is online.

Anything Alice writes before the Welcome arrives waits, sealed, on her phone,
and goes out when the Welcome arrives. The member-id check ties the chat to the
person you checked, so the chat is encrypted to the right person and not only
encrypted. The precise rules, including replays and re-adding a contact, are in
the [Security Model](SECURITY_MODEL.md) §5.7.

---

## Step 3. A new key for every message

MLS doesn't encrypt messages with the group secret directly. It derives a fresh
**message key** for every message from a one-way chain, and deletes each key
right after use. The chain only moves forward, so knowing the current key
reveals nothing about earlier ones.

That gives **forward secrecy**. Past messages stay confidential even if the
device is compromised later, because their keys were already deleted. The idea
comes from the authenticated key exchange literature; see
[Cohn-Gordon et al. 2017][signalanalysis].

A 1:1 chat never commits after it opens, so it does not get
**post-compromise security**, also called self-healing
([Cohn-Gordon, Cremers & Garratt 2016][pcs]), until it is replaced. Someone who
copies a phone's chat state can read later messages in that chat. A chat is
replaced when either side removes and re-adds the other, or loses its chat
state, and sends a fresh KeyPackage. A group chat heals as its members' commits
refresh their keys.

> **The recipient must be online once.** Opening a chat needs Bob's phone to
> answer Alice's KeyPackage with a Welcome. After that, neither phone needs the
> other awake. Messages wait in a relay mailbox or travel over Bluetooth until
> the recipient comes online.

---

## Step 4. Group chats with MLS

Group chats use the same MLS protocol as 1:1 chats, with up to 128 members. MLS
keeps one key schedule for the group, and a membership change costs work that
grows with the logarithm of the group size, not linearly. Swift, the FFI, the
relay, and the transports handle typed commands, public policy, and opaque
ciphertext. They never touch MLS secrets.

![Group chats on the group relay: register, Welcome drop, authenticate, append and fetch](diagrams/pigeon_06_group_relay.svg)

The owner picks one of their relays for the group. That relay runs both the
group's ciphertext mailbox and its MLS coordinator. The coordinator puts
membership and policy commits that arrive at the same time in order and signs a
receipt for each. It is not a group authority. Every client checks the receipt,
the MLS commit, and Pigeon's signed group policy before it changes state. The
coordinator has no plaintext and no group keys.

After the group is created, the owner can be offline. An admin invites a
contact inside their 1:1 chat. The admin asks for the contact's join material,
and the contact sends it back. Once the add commit lands, the admin sends a
small notice that says where the group's Welcome is stored on the relay. People
who are not contacts join through an [invite link](#invite-links). The group's
relay completes the coordination.

A member who leaves signs an MLS self-remove proposal and posts it to the group
relay. Every admin reads it there, and any admin who is online commits the
removal without waiting for the owner. The member needs no 1:1 chat with an
admin. A proposal is bound to its epoch, so a leave still pending when the group
moves to a new epoch is proposed again.

Pigeon groups follow these rules:

- 1 to 128 members, and members can be added and removed.
- A permanent owner who cannot be demoted or removed. Admins can add and remove
  members and promote and demote other admins. No admin can demote themself.
- Members other than the owner can leave at any time. An online admin commits
  the leave.
- The owner can dissolve the group for good. Nobody can post after that, but
  the relay keeps the group readable for one group TTL (30 days by default), so
  members who were offline still learn it ended.
- Only the owner can change the group name or its relay. Group traffic uses the
  group's relay only. The local mesh carries 1:1 chats, not group chats.
- Membership and policy changes appear as status entries in the conversation.
  Verification failures appear as security warnings.
- "Delivered to" counts arrive in batches. Each phone waits 2 seconds, or half a
  second per member in groups of more than four, and then confirms everything it received in
  one encrypted receipt, so a busy group doesn't flood its relay mailbox.

![Epochs bound who can read what: new members cannot read earlier epochs, removed members cannot read later ones](diagrams/pigeon_07_group_epochs.svg)

MLS moves the group to a new **epoch** after each membership change. A new
member receives the current epoch's secrets, not the keys for earlier messages.
A removed member, or one who left, does not receive later epoch secrets. So
Pigeon shows new members only messages sent after they joined, and the relay
cannot get around that.

Each group message is encrypted once for the MLS group and uploaded to the
group mailbox, so a sender doesn't encrypt a copy per member. Only a contact's
invitation steps travel in 1:1 chats, because a new member cannot authenticate
to the group mailbox until it joins. Leaving does not use 1:1 chats.

Each client saves two relay cursors. One tracks group messages. The other is
the sequence number of the last signed coordinator receipt. When the relay
signals new data, the client fetches both in bounded batches until nothing is
left. If an authenticated coordinator entry fails validation, the client
records a security warning and saves the receipt as consumed, so one bad entry
cannot block every later valid commit.

When the owner dissolves the group, the relay marks it ended for good. It stops
taking new messages and policy changes at once, but keeps read access and the
final coordinator commit for one group TTL, so offline members can still learn
that the group ended. Then the relay deletes the group.

### Invite links

![Joining by invite link through a sealed invite inbox on the group relay](diagrams/pigeon_08_invite_link.svg)

An admin can share a group as a link or a QR code. The link's URL fragment
carries a random bearer secret, the group, its relay, the coordinator's public
key, the mode, an expiry, and the ML-KEM-768 public key of a short-lived inbox
made for this invite. A browser doesn't send a URL fragment to a server, so the
bearer secret stays out of ordinary HTTP requests. The link holds no admin's
long-term identity. The invite inbox's private key stays in the admin's
encrypted core checkpoint until the invite is revoked or expires.

The joiner's app makes a throwaway inbox key of its own for replies. It seals a
request to the invite's key with HPKE
([RFC 9180](https://www.rfc-editor.org/rfc/rfc9180)) and deposits it in an
invite inbox on the group's relay. The sealed request holds the joiner's intent,
signed with their root key, a fresh request ID, and a reply address. The two
apps then exchange the join request and the joiner's MLS join material, bound to
their root key, each sealed the same way. The relay sees only pseudonymous inbox
keys and opaque bytes. It cannot read or approve the request, or link it to
either person's identity.

The request waits until an admin's app connects to the inbox. A public invite
is accepted automatically while it is current and the group has fewer than 128
members. A private invite asks the admin to approve each request. The admin's
app then runs the ordinary MLS Add, and coordinator receipts order joins that
race each other. As for every add, the admin leaves the Welcome once on the
group relay under a random locator, because a Welcome is too large for a
mailbox once a group has a dozen members. The admin sends the joiner only that
locator and the Welcome's hash, sealed to the joiner's reply inbox. The joiner
fetches the Welcome with the locator and checks the hash.

Declining, expiry, revocation, removal of the admin who made the link, or a full
group stops further joins from that link. Revoking a link does not remove people
who already joined. The joiner's app shows the request as pending, approved,
rejected, expired, or full. It shows the joiner as a member only after it
validates the Welcome, the group policy, and the coordinator key.

### Coordinator and relay recovery

If the group's coordinator can no longer make progress, any current admin can
propose a replacement relay. Recovery does not create a new group or make the
proposing admin an authority. The proposal binds the last accepted epoch, the
policy and roster hashes, the last coordinator receipt, the replacement relay's
URL and coordinator key, and the exact set of next capabilities.

![Replacing a stuck coordinator with an admin-endorsed recovery commit](diagrams/pigeon_09_recovery.svg)

More than half of the current admins other than the owner must endorse that
exact proposal. When the group has no other admins, the owner signs it alone.
The replacement relay registers rotated capabilities and orders one recovery
commit. Each client checks the recovery certificate, the signed receipt, the
MLS commit, and that the policy fields are unchanged before it switches.
Recovery controls are encrypted once with MLS and carried in the existing group
mailbox. Group traffic doesn't use the local mesh, so if that relay can't reach
enough endorsing admins and the rest of the members, recovery waits. It never
resets identity state or exposes the control data.

### Photos, videos, and files

A photo or a video is too large for a chat message, so it travels beside the
message. The sender's app picks a fresh random key for each attachment, splits
the file into 1 MiB pieces, and encrypts each piece with AES-256-GCM under that
key. The last piece is padded, so the relay learns only a rough size. Each
encrypted piece goes to a relay as a blob, named by the SHA-256 hash of its
bytes.

The chat message then carries a small pointer inside MLS: where the blobs are,
their hashes, the key, the file's type and size, and a small preview image.
Only the people in the chat can read the pointer. Each of them fetches the
blobs, checks every hash, and decrypts. The relay holds only encrypted pieces
it can't open. It deletes each one after every reader has had three tries to
fetch it, or after 30 days.

Photos are re-encoded before sending, which removes their location and other
camera details. The sender can choose to keep the location for one message.
Videos are converted to 1080p with their details removed. Files go as they
are. The design and its limits are in
[ADR 0011](adr/0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md).

---

## Step 5. Changing a message after it is sent

Editing a message, deleting it for everyone, a read receipt, and a typing
indicator each change or describe a message that another phone already holds.
Each one is an ordinary MLS message in the same chat, so MLS encrypts it and
proves who sent it, as it does for text
([ADR 0014](adr/0014-message-changes-and-presence-ride-in-mls.md)).

![Edits and receipts travel quietly, typing travels live, and each phone checks who made a change](diagrams/pigeon_11_message_changes.svg)

- **Edit.** You can edit a message you sent for 15 minutes. The edit carries
  the whole new text. Photos and files on the message never change. Others see
  "Edited" under the message and can tap it to see up to 20 earlier versions.
- **Delete for everyone.** You can delete a message you sent for 24 hours.
  Every phone replaces it with "This message was deleted" and drops its text,
  earlier versions, reactions, link preview, and stored photos and files.
- **Read receipts.** Each phone says which messages it showed you, at most once
  every 2 seconds. A 1:1 chat shows "Read", and a group shows "Read by N".
  Read receipts are on by default. Turning them off in a chat's info works
  both ways: your phone sends none in that chat and shows none.
- **Typing.** While you type in an open chat, your phone says so at most once
  every 10 seconds, and says you stopped after 5 seconds without a keystroke.
  The other phone hides the indicator 15 seconds after the last one. Pigeon
  never sends typing to someone you blocked, in a group with a member you
  blocked, or in a message request.

**Who may change a message.** Each receiving phone checks every edit and
delete itself. MLS names the sender of the change, and that sender must be the
sender of the original message. The window counts from when this phone
received the original, by this phone's own clock. A change that fails either
check is ignored. So nobody can rewrite someone else's message, and a sender
can't backdate a change to slip past the window. One function in
`pigeon-core`, `check_message_change`, makes this decision for the app, the
terminal client, and any app that embeds Pigeon.

**What the relay does with them.** A relay normally stores a message and sends
the recipient's phone a push. Edits, deletes, and read receipts are marked
*quiet*: the relay stores them but sends no push, so none of them lights up a
phone. Typing is marked *live*: the relay passes it to the recipient's open
connection and stores nothing. If the recipient is offline, the typing
indicator is lost, which is the point. None of the four makes a notification.

---

## Step 6. Link previews built by the sender

A link in a chat shows a card with the page's title, site, and description.
Something has to load the page to build that card. If the receiving phone
loaded it, the site would learn who got the link and when, and anyone who sent
you a link to their own server would learn your IP address.

So the sender's phone builds the preview when you send, and it travels inside
the encrypted message
([ADR 0013](adr/0013-the-sender-builds-link-previews.md)). The person you
message never loads the link. Your phone loads only the page's HTML, with no
cookies, and gives up after 8 seconds, 512 KiB, or 3 redirects. It never builds
a preview for an IP address, a local name such as `printer.local`, or a Pigeon
contact or invite link.

The sender chooses what the card says, so the card always shows the link's
real host. A host with lookalike characters is shown in its `xn--` form, and
Pigeon asks before it opens one. You can remove a preview before you send, or
turn previews off under **Menu**, **Privacy**, **Link Previews**. With
previews off, no site sees your phone when you send a link.

---

## Step 7. Blocking someone

Blocking someone refuses their messages, message requests, and attempts to
open a chat with you, and deletes your 1:1 chat with them. It also reaches into
groups ([ADR 0015](adr/0015-blocking-reaches-into-groups.md)):

- **They can't add you to a group.** If the admin who added you is someone you
  blocked, your phone throws the group's Welcome away and never joins. Their
  phone still lists you as added, but you hold no keys and read nothing.
- **Their messages in a group you share are collapsed.** Every member must
  process every group message to stay in step with the group, so their
  messages still arrive. Pigeon shows each one as "Message from a blocked
  person" until you tap **Show**. They raise no alert, don't count as unread,
  and are left out of the chat list, reply quotes, search, reaction counts,
  and the chat's Photos. Unblocking shows them again.

Blocking is private. Nothing tells the person you blocked.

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
