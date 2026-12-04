# 0006. A headless client crate owns delivery; hosts own history

- Status: Accepted
- Date: 2026-12-04

## Context

`pigeon-core` is a sans-I/O state machine. A host executes commands, reads
outbound items and events from a sealed checkpoint, carries the items to
relays, and acknowledges both once its own state is durable. Everything between
the core and a person lives twice, and neither copy is complete:

- `pigeon-cli` (Rust, about 2,750 lines under `engine/`, `relay/`, `card.rs`,
  `identity.rs`, `vault.rs`, `tls.rs`) handles 1:1 chats only. It routes
  `OUTBOUND_KIND_PAIRWISE` and drops the other 14 outbound kinds.
- The iOS app (Swift, about 2,760 lines of relay transport under
  `Core/Transport/` and 1,420 lines of core orchestration under
  `Core/Session/`) handles every kind: group relay protocol 9 with admission
  work, capability challenges, coordinator receipts, Welcome drops, and invite
  inboxes.

Two goals need that logic in one headless place. An end-to-end test of the
whole system cannot use iOS simulators, so it needs clients that run on Linux.
Other apps and services want to embed Pigeon as a messaging backend, so they
need a library with a small API.

A prototype copied the CLI's six non-terminal modules into a library crate.
It compiled with one change (a test root CA for TLS). Two instances then paired
by card and exchanged 1:1 messages both ways through a real `pigeon-relay`
behind `scripts/live-relay/tls_proxy.py` (OpenSSL 3.5.6), with rustls offering
only `X25519MLKEM768`. See
[the plan](../design/client-harness-sdk-plan.md#prototype-evidence).

## Decision

A new workspace crate, `pigeon-client`, owns everything between `pigeon-core`
and a host that a host should not have to rewrite:

- **Routing.** A pure function maps each `OutboundItem` to a typed relay action
  and each inbound frame to a core command and a disposition (consume or keep
  for redelivery). It covers all outbound kinds.
- **Transport.** Mailbox protocol 5, group relay protocol 9, and invite
  inboxes over WebSockets, with TLS key exchange `X25519MLKEM768` only.
- **The delivery loop.** Deposit, receipt, retry, and acknowledgement, re-derived
  from the core snapshot, so a crash replays work instead of losing it.
- **The contact directory.** Display name, relay hints, and trust level per
  member id. Relationship and blocking stay in the core.
- **Sealed storage** behind a `SealedStore` trait. The crate provides the CLI's
  Argon2id and XChaCha20-Poly1305 vault as one implementation; a host can supply
  its own, as the iOS app would with its Keychain and file protection.

Message history belongs to the host. The client hands each core event to the
host as an at-least-once `Event` with a stable id. The client acknowledges the
event to the core only after the host acknowledges it to the client. A crash in
between redelivers the event, and the host deduplicates by id. The CLI keeps its
history in its own vault.

`pigeon-ffi` stays the only crate that links UniFFI. It gains bindings for the
`pigeon-client` API.

## Alternatives considered

- **The client owns history too** (the CLI engine as it is): an app with its own
  store, such as the iOS `ConversationStore`, would have two owners of history.
  Notices sent without an acknowledgement lose a message when the host crashes
  after the client acknowledged the core.
- **Two crates, a sans-I/O `pigeon-client-proto` and a tokio runtime**: the
  routing table is small and pure, so a module boundary inside one crate
  gives the same testability without a second published API.
- **A shared relay frame crate used by both the relay and the client**: one
  definition of each frame, but it refactors the relay's mailbox, group, and
  invite handlers. A golden frame corpus that the relay, the Rust client, and
  the Swift app each test against catches the same drift, covers the Swift
  encoder too, and leaves the relay alone.
- **Port the Swift orchestration to Rust and switch the app at once**: the app
  depends on things Rust cannot own on iOS: background `URLSession`, the
  notification extension, which must not touch core state, Keychain
  accessibility, and locked-device rules. The app adopts the client in pieces,
  routing first, each piece a separate decision.
- **Drive the app on simulators for end-to-end coverage**: simulators are not
  available to the harness or to Linux CI.

## Consequences

- The CLI, the end-to-end harness, and embedding hosts share one delivery
  implementation. Groups, invites, and blocking reach the CLI's library without
  terminal work.
- A relay protocol change has three implementations to update: the relay, the
  client, and the Swift app. The golden corpus makes each one fail its own
  tests until it is updated.
- The event contract is at-least-once. Every host must deduplicate by event id.
- The crate's license is an open operator decision. It links `pigeon-core`
  (`AGPL-3.0-only`), so a closed app that embeds it takes on AGPL obligations
  unless the core and the client are relicensed or dual-licensed.
- `AGENTS.md` gains the crate in its architecture and repository map, and the
  rule that history belongs to the host.
