# How Pigeon compares with Signal and Telegram

Signal and Telegram are the two messengers people most often ask about. This
page says where Pigeon makes a different choice, what that choice gives you,
and where Signal or Telegram is still ahead.

Pigeon is pre-release and has not been independently audited. Signal has been
audited, studied by researchers for over a decade, and used by millions of
people. Read the advantages below as design differences, not as a claim that
Pigeon is safer today.

## At a glance

| | Pigeon | Signal | Telegram |
| --- | --- | --- | --- |
| End-to-end encrypted by default | Every chat, 1:1 and group | Every chat, 1:1 and group | No. Only opt-in 1:1 secret chats |
| Group encryption | MLS (RFC 9420) | Signal's own group system over pairwise sessions | None. Groups are cloud chats |
| What you sign up with | Nothing. A key made on your phone | A phone number | A phone number |
| Works with no internet | Yes. Bluetooth mesh and local Wi-Fi | No | No |
| Who runs the servers | Anyone. Federated relays you can host | Signal only | Telegram only |
| Post-quantum key exchange | ML-KEM-768 only | X25519 and ML-KEM together | No |
| Post-quantum signatures | ML-DSA-65 | No. Identity keys are Curve25519 | No |
| Server source code | Open (AGPL-3.0) | Open (AGPL-3.0) | Closed |
| Hides the sender from the server | 1:1 chats, after first contact (sealed sender) | Yes (sealed sender) | No |
| Several devices on one account | No. You move the identity | Yes. Linked devices | Yes. Cloud sync |
| Independent audit | Not yet | Yes | Not of the server |

## Where Pigeon makes a different choice

### No phone number and no account

Signal and Telegram both register you with a phone number. A phone number ties
your messenger to a real-world identity that your carrier, and often your
government, already knows. Signal usernames let you hide the number from
contacts, but Signal still needs one to register.

Pigeon has no accounts. On first launch, your phone makes an ML-DSA-65 key
pair, and the key's hash is your identity. You add a contact by scanning their
QR code in person or by opening a contact link they send you. No server ever
learns a phone number, an email address, or a name you didn't type into a
contact card yourself.

### It works without the internet

Signal and Telegram need a connection to their servers. During an outage, on a
plane, or where the network is shut down, they stop.

Pigeon phones in range talk over Bluetooth LE and same-network Wi-Fi with no
server at all. Nearby Pigeon phones forward ciphertext they can't read, so a
message can cross a crowd. When the same contact is far away, the same
ciphertext goes through a relay instead. See
[Delivery and privacy](DELIVERY_AND_PRIVACY.md) for how each transport works.

### No single operator

Signal runs the only Signal service, and Telegram runs the only Telegram
service. If that company is pressured, blocked, or shut down, everyone on it
is affected.

Pigeon relays are federated, like email. Each person lists the relays they can
be reached at, and anyone can run one on a small server.
[Host a relay](host-a-relay.md) shows how. A relay stores ciphertext addressed
by a hash of a public key. It can't read messages, sign as anyone, or hand
your mailbox to someone else. It can still drop messages and see metadata,
which the [security model](SECURITY_MODEL.md#61-relay-transport-for-remote-delivery-on-by-default)
describes.

### Post-quantum for every key, including signatures

An attacker can record encrypted traffic today and decrypt it once a large
quantum computer exists. Keys built on elliptic curves or finite-field
Diffie-Hellman are open to that attack.

- **Telegram** uses 2048-bit finite-field Diffie-Hellman, which a quantum
  computer breaks.
- **Signal** added ML-KEM to its first key agreement (PQXDH) and to its
  ratchet (SPQR), each next to X25519. Its identity keys and signatures are
  still Curve25519. Recorded messages are protected. Authentication isn't
  post-quantum yet, so a future quantum attacker could impersonate someone in a
  new session.
- **Pigeon** uses only post-quantum public-key cryptography: ML-KEM-768 for key
  establishment, ML-DSA-65 for every signature, and MLS ciphersuite `0x0051`.
  No classical public-key algorithm protects a message.

This choice has a cost. Signal's hybrid design stays secure if ML-KEM turns
out to be weak, because X25519 still holds. Pigeon has no classical fallback.
It relies on ML-KEM-768 and ML-DSA-65 alone, which NIST standardized in 2024.
[ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md) records the
decision and the alternatives. Post-quantum signatures also make each message
about 3.3 KB larger.

### One standard protocol for every chat

Every Pigeon chat is an MLS group, the IETF standard for group messaging
(RFC 9420). A 1:1 chat is a group of two. So one well-analyzed protocol, run by
the OpenMLS library, handles every message, and adding the hundredth member to
a group costs about the same as adding the tenth.

Signal uses its own protocols for 1:1 chats and groups. Both are well studied,
but they aren't a published standard that other software can implement.
Telegram's groups have no end-to-end encryption at all.

### End to end by default, everywhere

Telegram's normal chats, groups, and channels are "cloud chats". They're
encrypted between your phone and Telegram's servers, and Telegram holds the
keys. Telegram can read them, and so can anyone who gets into those servers or
compels Telegram to hand them over. End-to-end encryption exists only in secret
chats, which you start by hand, which are 1:1 only, and which stay on one
device.

In Pigeon, as in Signal, there is no unencrypted mode. Every chat, every group,
every attachment, and every edit, reaction, and read receipt is end-to-end
encrypted.

### Proofs for the steps Pigeon adds

MLS, Signal's protocols, and Telegram's MTProto have all been studied by
outside researchers. MTProto has the weakest record. In 2022, Albrecht,
Mareková, Paterson, and Stepanovs found four attacks on it ("Four Attacks and
a Proof for Telegram", IEEE S&P 2022).

Pigeon adds its own steps on top of MLS, such as opening a chat from a QR
card and proving to a relay that a mailbox is yours. The
[`formal/` directory](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
holds ProVerif models of those steps. ProVerif checks each security property
against an attacker who controls the network and every relay, for any number
of users and sessions. Each model also has broken variants that ProVerif must
catch, so a property that can't fail doesn't count as proved. CI runs them on
every change. The models describe the code, but they don't prove the Rust and
Swift code is correct.

### Open protocol code you can embed

Pigeon's messaging core, mesh, and client library are `MPL-2.0`, so another app
can embed Pigeon messaging. See [Embed Pigeon](pigeon-client/index.md). Signal's
`libsignal` is open source under AGPL-3.0. Telegram publishes its client apps,
but its server is closed, so nobody outside Telegram can check how it handles
cloud chats.

## Where Signal or Telegram is ahead

- **Maturity.** Signal has outside audits, a long public record, and a large
  security team. Pigeon has none of these yet. The
  [security review](SECURITY_REVIEW.md) lists what must happen before an
  audit.
- **Metadata.** Both seal 1:1 messages, so the server doesn't see who sent
  one. A Pigeon relay still sees the first contact between two people, and
  the group relay sees which member posts in a group. Signal's contact
  discovery and group system hide your contacts and groups. A Pigeon relay
  sees IP addresses, timing, message sizes, and which mailbox address
  receives each message
  ([ADR 0016](adr/0016-one-to-one-messages-are-sealed-to-the-recipient.md)).
  Padding and Tor routing are planned, not built.
- **Recovery after a compromise.** Signal's ratchet heals after each round
  trip. If someone copies Signal's session state from your phone, they lose
  access once you and your contact exchange new messages. A Pigeon 1:1 chat
  stays in its first MLS epoch and doesn't heal until the chat is replaced.
  Pigeon groups heal as members commit.
- **Several devices.** Signal links a phone to desktops and tablets. Telegram
  syncs every cloud chat to every device. A Pigeon identity lives on one
  device, and you move it to a new phone with a one-time transfer.
- **Platforms.** Pigeon has an iPhone app, which also runs on Apple Silicon
  Macs, and a terminal client for macOS, Linux, and Windows. Signal and
  Telegram run on Android, desktop, and the web.
- **Features.** Signal and Telegram have voice and video calls, and Telegram
  has channels, bots, and very large public groups. Pigeon has none of these.
- **Your contacts.** Your friends are probably already on Signal or Telegram.

## When Pigeon fits

Pigeon fits when you need to message without a phone number, without trusting
a single company, without the internet, or with protection against a future
quantum computer for both secrecy and authentication. If you need audited
security today, several devices, calls, or the people you already talk to,
Signal is the better choice. If you need end-to-end encryption, Telegram's
default chats don't provide it.
