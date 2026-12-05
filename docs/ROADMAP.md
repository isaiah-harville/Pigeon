# Roadmap

This page lists the decisions Pigeon is built on, the work in progress, and the
known gaps. What has already shipped is in [CHANGELOG.md](https://github.com/isaiah-harville/Pigeon/blob/main/CHANGELOG.md).
The security design is in [SECURITY_MODEL.md](SECURITY_MODEL.md), and the audit
to-do list is in [SECURITY_REVIEW.md](SECURITY_REVIEW.md).

## Locked architecture decisions

- **Platforms:** iOS is the only app target. On Apple Silicon Macs the app runs
  unmodified as an iPad app, so there is no separate macOS or Catalyst target.
  visionOS is dropped. The terminal client covers macOS, Linux, and Windows.
- **Topology:** every transport (BLE mesh, local Wi-Fi, and relays) forwards
  ciphertext it cannot read.
- **Remote delivery:** a self-hostable, federated, zero-knowledge relay is on by
  default and can be turned off, as are content-free push wake-ups. Relays are
  never trusted for confidentiality, authentication, or integrity.
- **Locked delivery:** receiving while the phone is locked is always on, with no
  setting to turn it off
  ([ADR 0010](adr/0010-receiving-while-locked-is-always-on.md)).
- **Embedding:** the headless `pigeon-client` crate owns delivery and leaves
  history to its host
  ([ADR 0006](adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)),
  and the SDK path is MPL-2.0 so closed apps can embed it
  ([ADR 0007](adr/0007-the-sdk-path-is-mpl-2-0.md)).
- **Crypto:** every asymmetric primitive is post-quantum only: ML-KEM-768 and
  ML-DSA-65 ([ADR 0002](adr/0002-post-quantum-only-asymmetric-cryptography.md)).
  Every chat, 1:1 or group, is an MLS (RFC 9420) group on suite `0x0051`,
  through OpenMLS in the Rust `pigeon-core`
  ([ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md)).
  libsignal was rejected because its AGPL license conflicts with App Store
  distribution, its design is coupled to Signal's servers, and its identity
  signatures stay classical. A Rust core keeps the protocol
  portable across clients, and the app reaches it through a UniFFI bridge.
- **Storage:** history is encrypted at rest under a key gated by biometrics or
  the passcode. Each chat can switch to ephemeral mode, which stores nothing.
- **Identity:** an on-device ML-DSA-65 root key, named by its SHA-384 member
  id, signs each of the member's MLS leaf keys. There are no accounts or phone
  numbers. Trust comes from an
  in-person QR exchange and a safety-number comparison.
- **Mesh:** framing, dedup and TTL flood routing, BLE fragmentation, and the
  session envelope live in the shared Rust `pigeon-mesh` crate. It carries
  opaque ciphertext, holds no crypto, and uses small fixed-width headers instead
  of protobuf so packets fit small BLE MTUs.

## Shipped in 2.0

App 2.0.0 and 2.0.1, with relay 0.6.0. Details are in the changelog.

- Post-quantum only: ML-KEM-768 and ML-DSA-65, MLS suite `0x0051`, and every
  1:1 chat a two-member MLS group. Olm is gone.
- Version 4 contact cards (member id, mailbox address, name, relay URLs).
- Group Welcomes dropped once on the group relay, so groups of 13 or more form
  over relays and people join by invite link
  ([ADR 0005](adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
- Relay moves announced inside each chat, with a dropped relay still read until
  it drains or for 30 days.
- `pigeon-client`, the `PigeonClientSDK` Swift package, the embedding guide, and
  directory-vouched contacts
  ([ADR 0008](adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).
- The `scripts/e2e.sh` end-to-end suite as a release gate, and ProVerif models
  of first contact, mailbox ownership, Welcome drops, and group capabilities in
  `formal/`.
- Receiving while locked always on (2.0.1).

## In progress

- **Post-quantum release checks on devices.** Two-phone pairing by QR,
  locked-device delivery on all three paths, BLE delivery time, notification
  extension memory, and ML-DSA-65 time on an iPhone are measured only in tests
  or on a Mac so far. The open items are listed in
  [the migration plan](design/post-quantum-migration-plan.md).
- **Release validation for groups and identity move.** Physical multi-device,
  invite-link, two-phone interruption, and locked-delivery checks remain release
  gates.
- **Security hardening and audit prep.** Traffic-analysis resistance (padding
  and cover traffic), key zeroization, constant-time compares, and logging
  discipline. See [SECURITY_REVIEW.md](SECURITY_REVIEW.md).
- **UI polish** for chats and contacts.
- **Publishing the SDK.** `scripts/package-sdk.sh` builds the package, but
  nothing is published yet.

## Next

- **Relay metadata minimization.** Sealed-sender addressing, padding, and
  optional Tor routing so the relay sees as little as possible (audit items
  14 and 16).
- **External security audit.** Required before any claim that Pigeon is secure.

## Horizon

These transports would carry the same end-to-end ciphertext:

- **Longer local reach.** Wi-Fi Aware for infrastructure-free links, and LoRa
  for off-grid text over kilometers (needs extra hardware).
- **Delay-tolerant data mules.** A device holds ciphertext addressed to someone
  else and delivers it when it next meets them, so physical movement bridges
  disconnected clusters.
- **Tor hidden services** for metadata privacy, in the style of Briar.
- **Direct peer-to-peer over the internet.** NAT traversal usually needs a TURN
  relay, so this helps only partly.

Metadata is the main risk these add. Sealed sender, onion routing, padding, and
cover traffic are the planned mitigations.

## Tracked gaps

- **1:1 chat replacement loses in-flight messages.** If one side loses its chat
  state while keeping its identity, or removes and re-adds the contact, it sends
  a fresh KeyPackage and the other side replaces the chat. Messages sent on the
  old chat in between are lost and show as undelivered. Removed peers' issue
  times are kept so replays cannot reopen a chat, but only the newest 1,024. See
  [ADR 0004](adr/0004-one-to-one-chats-are-two-member-mls-groups.md).
- **No post-compromise healing in a 1:1 chat.** A 1:1 chat never commits after
  it opens, so it heals only when it is replaced.
- **Provisional MLS code points and an unaudited `ml-dsa`.** A different suite
  value in the final RFC is another clean break. See
  [SECURITY_REVIEW.md](SECURITY_REVIEW.md#audit-scope-post-quantum-release).
- **Two BLE links per pair.** Two dual-role devices form two
  central-to-peripheral links, so each message crosses BLE twice. Mesh dedup
  drops the duplicate, so this costs efficiency, not correctness.
  CoreBluetooth shows the same peer as a `CBPeripheral` and a `CBCentral` under
  unrelated UUIDs and hides the MAC address, so the two roles can't be matched
  without an app-level handshake. The planned fix advertises a per-process
  instance ID, exchanges it over each link, and suppresses the redundant notify
  to a known instance. It keeps both links for redundancy and falls back to the
  current behavior when the instance is unknown. It is deferred because it needs
  on-device BLE verification and must not risk the delivery path.
- **The SDK's relay connections stop when iOS suspends the host app.** Keeping
  `pigeon-client`'s tokio runtime connected in the background is not solved.
- **Historical relay metadata is unbounded.** Inactive group authorization and
  coordinator receipt heads must survive for anti-rollback, so these durable
  records grow over time. The relay needs a database budget, capacity
  monitoring, and an archival or maintenance procedure that never resets a
  group's sequence.
- **Checkpoint and BLE memory costs are unmeasured on devices.** Each core
  command clones and serializes the whole checkpoint (bounded at 64 MiB), and
  BLE reassembly has a 4 MiB budget across sources (about 5.6 MB of heap at its
  worst, inferred from a Mac measurement in PQ-7). Stress measurements of
  checkpoint size and latency are needed before raising group limits.

## Standing principles

- Security-critical code stays small and auditable. Use audited libraries
  instead of implementing cryptography.
- Docs say plainly what is and isn't verified. Nothing is called secure until it
  has been audited.
