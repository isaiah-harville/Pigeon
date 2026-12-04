# 0004. 1:1 chats are two-member MLS groups opened by a KeyPackage

- Status: Accepted
- Date: 2026-12-04
- Supersedes: [0001](0001-fresh-pairwise-session-replaces-a-confirmed-one.md)

## Context

[ADR 0002](0002-post-quantum-only-asymmetric-cryptography.md) deletes Olm, so a
1:1 chat becomes an MLS group of two on suite `0x0051`. Olm let Alice encrypt
her first message from Bob's prekey bundle in his QR code. MLS needs a
KeyPackage (16 KB here) and a Welcome (28 KB), and the 1,952-byte ML-DSA-65
root key no longer fits a QR code. Pigeon has no KeyPackage directory, and the
relay must not become one. The invite mailboxes also used Olm one-shot
sessions.

ADR 0001 let a fresh Olm session from a peer replace a confirmed one, so that
removing and re-adding a contact, or losing local state, healed without both
sides re-adding. It refused replays by remembering the last 1,024 dropped
session ids.

## Decision

**Card.** The QR card is version 4: the owner's member id (SHA-384 of the
member-id domain and the root key, 48 bytes), their 32-byte relay mailbox
address, a name of up to 64 bytes, and up to four relay URLs, at most 600
bytes. It is unsigned: verifying a signature would need the root key, which is
the thing that does not fit. The member id is the commitment. A version 1 to 3
card is refused with `Error::LegacyContactCard`.

**First contact.** Whoever adds a contact from a card sends a KeyPackage to the
card's mailbox, over the relay or the mesh. Its leaf binding (extension
`0xf002`, signed with the leaf) names the card owner's member id as the only
peer and carries the issuer's clock in milliseconds. The owner's core checks
that the leaf names it, creates the two-member group, and replies with the
Welcome. A sender it does not know becomes an incoming message request, capped
at 50, exactly as before; their first message must carry their card, inside
the encryption, naming the authenticated sender. The adder accepts a Welcome
only for its outstanding KeyPackage, and only if the creator's leaf root key
hashes to the member id it scanned and the leaf names the adder as peer. That
check replaces Olm's identity binding. Anything sent before the Welcome waits
in the checkpoint and goes out after it.

**Crossing KeyPackages.** If each side has sent a KeyPackage and neither has a
chat, the side with the lower member id creates the chat and the other keeps
waiting for its Welcome.

**Replacement and replay.** Each contact records the newest issue time it has
seen from the peer, from their KeyPackage or their leaf in the chat. A
KeyPackage opens or replaces a chat only when its issue time is strictly
newer, and then the old group and its keys are deleted. Removing a contact
keeps that time in a list of the last 1,024 removed peers. A Welcome is
accepted only for this client's outstanding KeyPackage, whose private key
OpenMLS deletes on joining. So:

- Removing and re-adding a contact on either side, or losing local state, sends
  a fresh KeyPackage; the other side replaces the chat on its own. Messages
  sent on the old chat meanwhile are lost, as under ADR 0001.
- A replayed KeyPackage never replaces a live chat, never reopens one removed
  within the last 1,024 removals, and a crossing KeyPackage that arrives after
  its Welcome is refused. A replayed Welcome is refused.

**Invite mailboxes** seal each request, material, and reply with RFC 9180 HPKE
base mode using suite `0x0051`'s ML-KEM-768, HKDF-SHA384, and AES-256-GCM, a
distinct info string per payload, and the ticket digest as AAD.

**Safety number.** Each side's 30 digits come from its member id, iterated
5,200 times through SHA-512 under `pigeon.safety-number.v2`; the halves are
ordered by member id.

## Alternatives considered

- **Create the chat only after the owner accepts the request**: the request
  could carry no text, because nothing in the card lets Alice encrypt to Bob.
  Either the request is content-free or its text is readable by the relay.
- **Put an ML-KEM key in the card**: 1,184 bytes does not fit the QR budget.
- **A KeyPackage directory on the relay**: the relay would learn who fetches
  whose KeyPackage, and it would be a new service.
- **Sign the card**: a 3,309-byte signature, verifiable only after the key
  arrives.
- **Refuse replays by KeyPackage reference only**: a crossing KeyPackage that
  arrives after the Welcome was never seen, so its reference is unknown.
- **OpenMLS lifetime `not_before` as the issue time**: one-second resolution,
  so a re-add within a second of the old leaf would be refused.
- **Both sides create a chat when KeyPackages cross, keep the lower creator's**:
  messages sent on the losing chat are lost; waiting loses none.

## Consequences

- The owner's device answers a stranger's KeyPackage with a Welcome, which
  tells the stranger the device is online. The relay sees the KeyPackage, so the
  sender's root key and relay URLs, as Olm's envelope showed the sender on
  every message; the sender's name and card travel only inside the chat. Chat
  messages carry no sender in the clear.
- First contact needs the owner online once, for one round trip. Measured in
  process (release, Apple M5 Pro): 6.8 ms median to the first message, against
  2.4 ms for Olm on `main`. Sizes: card 132 B (Olm card 721 B), KeyPackage
  envelope 16,400 B, Welcome 28,501 B, first message 3,572 B, steady message
  3,450 B (Olm 1,206 B).
- Replacement depends on the peer's clock moving forward. If it moves back, a
  re-add from that device is refused until the clock passes the recorded time.
  That costs availability, not confidentiality or authenticity.
- Contacts are named by member id; the root key is known only once the chat
  exists. `OutboundItem.destination` for a chat is the recipient's mailbox
  address.
- The client checkpoint moves to version 3; an Olm-era checkpoint is refused.
