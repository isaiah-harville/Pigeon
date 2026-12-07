# 0016. 1:1 messages are sealed to the recipient

- Status: Accepted
- Date: 2026-12-06

## Context

A relay is never trusted for confidentiality, but it can still learn who
talks to whom. Before this decision a 1:1 chat message told it in three ways:

- The session-envelope header carried the sender's mailbox address next to
  the recipient's.
- The MLS `PrivateMessage` inside names its group id in the clear. A 1:1 chat
  is one MLS group used in both directions
  ([ADR 0004](0004-one-to-one-chats-are-two-member-mls-groups.md)), so a relay
  that sees mailboxes A and B both receive messages for group G knows that A
  and B talk, even with the sender field gone.
- A host could send a typing signal over the socket it had signed in to its
  own mailbox with, which names the sender.

Zeroing the header alone does not help while the group id stays in the
clear, so the message itself has to change.

## Decision

A 1:1 chat message to a peer that has said it can open sealed messages is
**sealed**: the MLS `PrivateMessage` is wrapped as
`PairwiseEnvelope.sealed`, which is a 12-byte random nonce followed by
AES-256-GCM of the whole MLS message.

- The key is the chat's MLS exporter secret for the label
  `pigeon.pairwise-seal.v1`, 32 bytes. Both members derive it from the chat
  they share. A 1:1 chat never commits, so the key lasts as long as the chat.
  It is stored with the contact in the sealed checkpoint
  (`StoredPairwiseContact.seal_key`) and replaced whenever the chat is.
- The associated data is `pigeon.pairwise-seal.v1` followed by the
  recipient's mailbox address, so a sealed message opens only in the mailbox
  it was sent to.
- The receiver tries each chat's seal key. The message inside must name the
  group of the chat whose key opened it, and it is then received exactly like
  an unsealed one: MLS authenticates the sender inside the encryption.
- Every payload a core sends inside MLS sets
  `PairwisePayload.accepts_sealed`. A core seals to a peer only after it has
  received an authenticated payload with that flag in the current chat
  (`StoredPairwiseContact.peer_accepts_sealed`). A 2.3.x peer never sets it,
  so it keeps getting plain MLS messages it can read. The flag travels inside
  MLS, so a relay cannot set or strip it.
- Hosts zero the session-envelope sender field for every 1:1 message, derive
  a deposit's request id from the bytes they publish rather than from
  anything that names the sender, and never send typing over a socket signed
  in to their own mailbox.

## Alternatives considered

- **Zero the header and keep plain MLS messages**: the shared group id still
  links the two mailboxes.
- **Per-direction MLS groups**: two groups per chat would hide the link only
  until both directions are seen, double the state, and change the chat
  protocol ADR 0004 settled.
- **Seal under a KEM to the recipient's long-term key (Signal's sealed
  sender)**: a fresh ML-KEM-768 encapsulation adds about 1 KB to every
  message and needs a sender certificate inside to stay authenticated. The
  chat already has a shared secret both sides hold and MLS already
  authenticates the sender inside, so an exporter key gives the same hiding
  for 28 bytes.
- **Rotate the seal key per message**: the chat's MLS ratchet already gives
  forward secrecy for the content. A sealed layer that is broken reveals only
  which chat a message belongs to, which the relay saw in the clear before.

## Consequences

- A relay sees a sealed 1:1 message's recipient mailbox, size, and timing,
  but not its sender or chat. It still sees the client's IP address and
  which socket deposits, so a host that deposits on a connection it also
  uses to sign in links the two. Routing over Tor, padding, and cover traffic
  are not part of this decision.
- First contact still reveals both people: the KeyPackage, the Welcome, and
  the messages sent before the peer's first payload arrive are unsealed.
- After a chat is replaced, messages to the peer are unsealed until the peer
  sends one in the new chat.
- A peer that downgrades to a release without sealing, keeping its state,
  cannot open sealed messages until the chat is replaced.
- Receiving a sealed message tries every chat's key, so it costs one AES-GCM
  attempt per contact. A chat opened before this release derives its key the
  first time a sealed message arrives.
- `formal/sealed_sender.pv` models the seal layer.
