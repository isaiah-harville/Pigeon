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
  default and can be turned off. Relays are never trusted for confidentiality,
  authentication, or integrity.
- **Crypto:** pairwise chats use Olm through the audited `vodozemac` crate in
  the Rust `pigeon-core`, with Pigeon's own Ed25519 identity binding on top.
  Group chats use MLS (RFC 9420) through OpenMLS in the same core. libsignal was
  rejected because its AGPL license conflicts with App Store distribution and
  its design is coupled to Signal's servers. A Rust core keeps the protocol
  portable across clients, and the app reaches it through a UniFFI bridge.
- **Storage:** history is encrypted at rest under a key gated by biometrics or
  the passcode. Each chat can switch to ephemeral mode, which stores nothing.
- **Identity:** an on-device Ed25519 root identity key signs Olm's Curve25519
  identity key. There are no accounts or phone numbers. Trust comes from an
  in-person QR exchange and a safety-number comparison.
- **Mesh:** framing, dedup and TTL flood routing, BLE fragmentation, and the
  session envelope live in the shared Rust `pigeon-mesh` crate. It carries
  opaque ciphertext, holds no crypto, and uses small fixed-width headers instead
  of protobuf so packets fit small BLE MTUs.

## In progress

- **Release validation for groups and identity move.** Physical multi-device,
  invite-link, two-phone interruption, and locked-delivery checks remain release
  gates.
- **Security hardening and audit prep.** Traffic-analysis resistance (padding
  and cover traffic), key zeroization, constant-time compares, and logging
  discipline. See [SECURITY_REVIEW.md](SECURITY_REVIEW.md).
- **UI polish** for chats and contacts.

## Next

- **Relay metadata minimization.** Sealed-sender addressing, padding, and
  optional Tor routing so the relay sees as little as possible (audit items
  12–16).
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

- **Pairwise session loss.** If one side loses its pairwise state while keeping
  its identity, or removes and re-adds the contact, its next message opens a
  fresh session that replaces the peer's old one. Messages the peer sent on the
  old session in between are lost and show as undelivered. Dropped session IDs
  are kept so replays cannot reopen them, but only the newest 1,024. See
  [ADR 0001](adr/0001-fresh-pairwise-session-replaces-a-confirmed-one.md).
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
