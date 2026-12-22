# Roadmap

This page lists the decisions Pigeon is built on, the work in progress, and the
known gaps. [CHANGELOG.md](https://github.com/isaiah-harville/Pigeon/blob/main/CHANGELOG.md)
lists what has shipped. [SECURITY_MODEL.md](SECURITY_MODEL.md) has the security
design, and [SECURITY_REVIEW.md](SECURITY_REVIEW.md) has the audit to-do list.

## Locked architecture decisions

- **Platforms.** iOS is the only app target. On Apple Silicon Macs the app runs
  unmodified as an iPad app, so there is no separate macOS or Catalyst target.
  visionOS is dropped. The terminal client runs on macOS, Linux, and Windows.
- **Topology.** Every transport forwards ciphertext it can't read. The
  transports are the BLE mesh, local Wi-Fi, and relays.
- **Remote delivery.** A self-hostable, federated, zero-knowledge relay is on by
  default, and so are content-free push wake-ups. You can turn either off.
  Pigeon never trusts a relay for confidentiality, authentication, or
  integrity.
- **Locked delivery.** Receiving while the phone is locked is always on. No
  setting turns it off
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)).
- **Embedding.** The headless `pigeon-client` crate owns delivery and leaves
  history to its host
  ([ADR 0006](adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)).
  The SDK path is MPL-2.0, so closed apps can embed it
  ([ADR 0007](adr/0007-the-sdk-path-is-mpl-2-0.md)).
- **Crypto.** Every asymmetric primitive is post-quantum only, ML-KEM-768 or
  ML-DSA-65 ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).
  Every chat, 1:1 or group, is an MLS (RFC 9420) group on suite `0x0051`, run
  by OpenMLS in the Rust `pigeon-core`
  ([ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md)).
  Pigeon doesn't use libsignal for three reasons. Its AGPL license conflicts
  with App Store distribution, its design is tied to Signal's servers, and its
  identity signatures are classical. A Rust core keeps the protocol portable
  across clients, and the app reaches it through a UniFFI bridge.
- **Storage.** History is encrypted at rest under a key gated by biometrics or
  the passcode. Each chat can switch to ephemeral mode, which stores nothing.
- **Identity.** An on-device ML-DSA-65 root key, named by its SHA-384 member
  id, signs each of the member's MLS leaf keys. There are no accounts or phone
  numbers. Trust comes from an in-person QR exchange and a safety-number
  comparison.
- **Mesh.** The shared Rust `pigeon-mesh` crate holds framing, dedup and TTL
  flood routing, BLE fragmentation, and the session envelope. It carries opaque
  ciphertext and holds no crypto. Its headers are small and fixed-width, not
  protobuf, so packets fit small BLE MTUs.

## Shipped in 2.0

App 2.0.0 and 2.0.1 shipped with relay 0.6.0. The changelog has the details.

- Post-quantum cryptography only. Pigeon uses ML-KEM-768, ML-DSA-65, and MLS
  suite `0x0051`, and every 1:1 chat is a two-member MLS group. Olm is gone.
- Version 4 contact cards carry a member id, a mailbox address, a name, and
  relay URLs.
- A group's Welcome is dropped once on the group relay. Groups of 13 or more
  form over relays, and people join by invite link
  ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
- A relay move is announced inside each chat. Pigeon keeps reading a dropped
  relay until it drains, for 30 days at most.
- `pigeon-client`, the `PigeonClientSDK` Swift package, the embedding guide, and
  directory-vouched contacts
  ([ADR 0008](adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).
- The `scripts/e2e.sh` end-to-end suite is a release gate. ProVerif models in
  `formal/` cover first contact, mailbox ownership, Welcome drops, and group
  capabilities.
- Receiving while locked is always on, since 2.0.1.

## Shipped in 2.3

App 2.3.2 goes out with relay 0.8.0, the terminal client 0.4.0, and
`pigeon-client` 0.5.0, and includes everything from app 2.1.0 on. The
changelog has the details.

- Photos, videos, and files in 1:1 chats and groups, as encrypted blobs on the
  recipient's relay or the group relay, with a Photos viewer for each chat
  ([ADR 0011](adr/0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md)).
  The terminal client sends and saves files.
- Edits for 15 minutes, deletes for everyone for 24 hours, read receipts, and
  typing indicators, in 1:1 chats and groups. Each receiver checks that MLS
  names the original sender. Relays store edits, deletes, and receipts without
  a push and never store typing
  ([ADR 0014](adr/0014-message-changes-and-presence-ride-in-mls.md)).
- Link previews built by the sender's phone and sent inside the encrypted
  message, and links shared into Pigeon from other apps
  ([ADR 0013](adr/0013-the-sender-builds-link-previews.md)).
- Blocking from a chat, contact info, or a group's member list. A blocked
  person can't add you to a group, and their messages in a group you share are
  collapsed ([ADR 0015](adr/0015-blocking-reaches-into-groups.md)).
- Muting with unread counts, kept on the phone. The locked alert stays generic
  ([ADR 0012](adr/0012-muting-a-chat-is-local-and-the-locked-alert-stays-generic.md)).
- Pinned, archived, and unread chats, swipe actions, copy and Delete for Me,
  group replies and reactions, and search over the history on the phone.
- Less CPU for idle clients and while groups form.

## In progress

- **Post-quantum release checks on devices.** Two-phone pairing by QR,
  locked-device delivery on all three paths, BLE delivery time, notification
  extension memory, and ML-DSA-65 time on an iPhone are measured only in tests
  or on a Mac so far.
  [The migration plan](design/post-quantum-migration-plan.md) lists the open
  items.
- **Release validation for groups and identity move.** Checks on several
  physical devices, invite links, interrupted two-phone moves, and locked
  delivery remain release gates.
- **Security hardening and audit prep.** This covers traffic-analysis
  resistance with padding and cover traffic, key zeroization, constant-time
  compares, and what Pigeon logs. See [SECURITY_REVIEW.md](SECURITY_REVIEW.md).
- **UI polish** for chats and contacts.
- **Publishing the SDK.** `scripts/package-sdk.sh` builds the package, but
  nothing is published yet.

## Next

- **Relay metadata minimization.** Padding and optional Tor routing, so the
  relay sees as little as possible. 1:1 messages are already sealed
  ([ADR 0016](adr/0016-one-to-one-messages-are-sealed-to-the-recipient.md)). These are
  audit items 14 and 16.
- **External security audit.** Pigeon makes no claim that it is secure until an
  audit is done.

## Horizon

These transports would carry the same end-to-end ciphertext:

- **Longer local reach.** Wi-Fi Aware for links with no infrastructure, and
  LoRa for off-grid text over kilometers. LoRa needs extra hardware.
- **Delay-tolerant data mules.** A device holds ciphertext addressed to someone
  else and delivers it when it next meets them. People carrying phones connect
  groups of devices that have no link between them.
- **Tor hidden services** for metadata privacy, as Briar uses them.
- **Direct peer-to-peer over the internet.** NAT traversal usually needs a TURN
  relay, so this helps only partly.

Metadata is the main risk these add. The planned mitigations are onion
routing, padding, and cover traffic, on top of sealed sender.

## Tracked gaps

- **1:1 chat replacement loses in-flight messages.** One side can lose its chat
  state while it keeps its identity, or remove and re-add the contact. It then
  sends a fresh KeyPackage, and the other side replaces the chat. Messages sent
  on the old chat in between are lost and show as undelivered. The core keeps
  removed peers' issue times so a replay can't reopen a chat, but only the
  newest 1,024. See
  [ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md).
- **A contact can use up join KeyPackages and group slots.** The core answers
  any contact's group join request, and joins any group a contact adds it to. It
  keeps the newest 128 unused join KeyPackages, so a contact who floods it with
  requests can cancel other people's group invitations that are still on the
  way. The checkpoint doesn't record who asked, so a limit for each contact
  needs a new stored field.
- **No post-compromise healing in a 1:1 chat.** A 1:1 chat never commits after
  it opens, so it heals only when it is replaced.
- **Provisional MLS code points and an unaudited `ml-dsa`.** If the final RFC
  gives the suite a different value, that is another clean break. See
  [SECURITY_REVIEW.md](SECURITY_REVIEW.md#audit-scope-post-quantum-release).
- **Two BLE links per pair.** Two dual-role devices form two
  central-to-peripheral links, so each message crosses BLE twice. Mesh dedup
  drops the duplicate, so this costs efficiency, not correctness.
  CoreBluetooth shows the same peer as a `CBPeripheral` and a `CBCentral` under
  unrelated UUIDs and hides the MAC address. The app can't match the two roles
  without its own handshake. The planned fix advertises a per-process instance
  ID, exchanges it over each link, and suppresses the redundant notify to a
  known instance. It keeps both links for redundancy and falls back to the
  current behavior when the instance is unknown. It waits for on-device BLE
  verification, because it must not risk the delivery path.
- **SDK background delivery is not tested on a device.** A host that runs its
  own relay with its APNs key receives 1:1 messages while iOS suspends it,
  through its notification service extension and a spool
  ([ADR 0017](adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)).
  The extension's memory on a device is unmeasured. A group message alone does
  not wake the host, and the client never unregisters a push token.
- **Historical relay metadata is unbounded.** Inactive group authorization and
  coordinator receipt heads must survive to stop rollback, so these durable
  records grow over time. The relay needs a database budget, capacity
  monitoring, and an archival or maintenance procedure that never resets a
  group's sequence.
- **Checkpoint and BLE memory costs are unmeasured on devices.** Each core
  command clones and serializes the whole checkpoint. The core refuses a command
  that grows it past 64 MiB, and opens one of up to 256 MiB so a client over the
  limit can shrink. BLE reassembly has a 4 MiB budget across sources. That is about
  5.6 MB of heap at worst, inferred from a Mac measurement in PQ-7. Raising
  group limits needs stress measurements of checkpoint size and latency first.

## Standing principles

- Security-critical code stays small and auditable. Use audited libraries
  instead of implementing cryptography.
- Docs say plainly what is and isn't verified. Nothing is called secure until it
  has been audited.
