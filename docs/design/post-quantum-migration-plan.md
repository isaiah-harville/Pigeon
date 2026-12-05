# Post-quantum migration plan

Goal: every asymmetric primitive Pigeon controls is ML-KEM-768 or ML-DSA-65,
with no classical component. Anything classical is a defect. Decision and
trade-offs: [ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md).

Status: shipped. `feat/pq-migration` merged to `main`, and app 2.0.0 and relay
0.6.0 carry it. The boxes still open below are the device checks in the
[release checklist](#release-checklist). The PR sections keep the record of how
each step landed, so some paths they name have since moved. The terminal
client's card and relay code is in `pigeon-client/src/card.rs` and
`pigeon-client/src/relay/wire.rs`, and groups speak group relay protocol 9.

## What changes

| Area | Before 2.0.0 | 2.0.0 |
| --- | --- | --- |
| 1:1 chats | Olm (`vodozemac`, Curve25519) | Two-member MLS group, suite `0x0051` |
| Groups | MLS `0x0001` (X25519, Ed25519, AES-128) | MLS `0x0051` (ML-KEM-768, ML-DSA-65, AES-256) |
| Root, MLS, capability, recovery, coordinator keys | Ed25519 | ML-DSA-65 (CryptoKit in the app, `ml-dsa` in Rust) |
| Identity move | P-256 key agreement | ML-KEM-768 (CryptoKit) |
| Contact card / QR | Full bundle in the QR | Version 4: SHA-384 member id, mailbox address, name, relay hints. The root key arrives in the KeyPackage or Welcome and is checked there |
| Safety number | Over Ed25519 keys | Over SHA-384 of the ML-DSA-65 root key |
| Relay auth | Ed25519 verify | ML-DSA-65 verify. Ed25519 registrations rejected |
| CLI TLS | rustls `ring`, classical groups | rustls `aws-lc-rs`, `X25519MLKEM768` (ADR exception) |
| Relay TLS | Operator's proxy | Documented proxy config with `X25519MLKEM768` |
| APNs JWT | ES256 | Unchanged (Apple requirement, ADR exception) |

Unchanged: AES-256-GCM vault, XChaCha20-Poly1305 + Argon2id CLI seal, SHA-2.

## Landing model

The change is a clean break, so no compatibility states. PRs stack on the
integration branch `feat/pq-migration`, each reviewed and green on its own. The
branch merges to `main` once, after PQ-9. Deploying the new relay and shipping
the app is a coordinated cutover that needs the operator's go.

## PRs in landing order

```
PQ-0 ─▶ PQ-1 ─┬─▶ PQ-2 ─▶ PQ-3 ─┐
              ├─▶ PQ-4 ─────────┼─▶ PQ-6 ─┐
              └─▶ PQ-5 ─────────┘         ├─▶ PQ-9
                  PQ-2 ─▶ PQ-7 ───────────┤
                  PQ-3, PQ-4 ─▶ PQ-8 ─────┘
```

| PR | Change | Depends on | Touches |
| --- | --- | --- | --- |
| PQ-0 | ADR, AGENTS.md invariants, plan | none | `docs/adr/`, `AGENTS.md`, `docs/design/` |
| PQ-1 | ML-DSA-65 identity keys in the core | PQ-0 | `pigeon-core/src/identity/{root,mls}.rs`, `group/` signatures, `proto/`, `Cargo.toml` |
| PQ-2 | Groups on suite `0x0051` | PQ-1 | `pigeon-core/src/identity/mls.rs`, `group/`, `storage/openmls.rs` |
| PQ-3 | 1:1 chats as two-member MLS. Delete Olm | PQ-2 | `pigeon-core/src/identity/pairwise/` (deleted), `client/transaction/pairwise*`, `wire/`, `proto/` |
| PQ-4 | Contact card v2 commitment + safety number | PQ-1 | `pigeon-core` card/fingerprint code, `proto/`, `pigeon-cli/src/card.rs` |
| PQ-5 | Relay verifies ML-DSA-65 | PQ-1 | `pigeon-relay/src/group/protocol.rs`, `coordinator/`, `mailbox/`, `Cargo.toml` |
| PQ-6 | FFI, Swift facade, app, extension | PQ-3, PQ-4, PQ-5 | `pigeon-ffi/`, `Pigeon/PigeonFFI/`, `Pigeon/Pigeon/Core/{Identity,Session,Contacts}`, `Pigeon/PigeonNotificationService/`, `Features/Contacts/` |
| PQ-7 | Mesh budget for PQ sizes | PQ-2 | `pigeon-mesh/src/fragment.rs`, `Pigeon/Pigeon/Core/Transport/PeerTransport.swift` |
| PQ-8 | CLI: PQ identity, PQ TLS, seal v2 | PQ-3, PQ-4 | `pigeon-cli/` |
| PQ-9 | Bans, docs, cleanup | all | `deny.toml`, `docs/`, `AGENTS.md`, `CHANGELOG.md` |

Review-gated (interaction changes, operator reviews before merge): PQ-4, PQ-6, PQ-7.

## PQ-0. Decision and invariants

- [x] Depends on: nothing
- [x] Edits: `docs/adr/0002-*.md` (status to Accepted), `docs/adr/README.md`, `AGENTS.md`, this plan
- [x] Builds: `AGENTS.md` states the PQ-only invariant, the one allowed draft feature, and the two exceptions, each linking ADR 0002
- [x] Result: a reader of `AGENTS.md` cannot add a classical asymmetric primitive without contradicting a written rule
- [x] Unit: n/a (docs)
- [x] Live: `rg -n 'post-quantum' AGENTS.md` shows the invariant and the ADR link
- [x] Perf: n/a

## PQ-1. ML-DSA-65 identity keys in the core

- [x] Depends on: PQ-0
- [x] Edits: replace `ed25519-dalek` with `ml-dsa` (pinned exact) in `pigeon-core`. One `SigningPublicKey` type for every purpose. Protobuf key/signature fields become length-checked bytes (1,952 B key, 3,309 B signature)
- [x] Builds: root, MLS credential, capability, recovery, and coordinator signatures are ML-DSA-65 with the existing domain-separation strings. Checkpoint version bumps and an older checkpoint is refused with a named error. The MLS credential key moved with suite `0x0051` in PQ-2.
- [x] Result: the core cannot construct or accept an Ed25519 key. Olm went with PQ-3.
- [ ] Unit: sign/verify per purpose. wrong-purpose signature rejected. Truncated key and signature rejected. Old checkpoint refused. NIST ACVP ML-DSA-65 vectors pass. Done except the ACVP vectors. A CryptoKit-to-Rust test in both directions covers interop meanwhile.
- [x] Live: `cargo test --manifest-path pigeon-core/Cargo.toml` green. `cargo tree -p pigeon-core -i ed25519-dalek` finds nothing. Met as narrowed to direct dependencies (lead decision. PQ-9's `deny.toml` enforces it). Tests are green and `pigeon-core` has no direct `ed25519-dalek` dependency, not even for tests (PQ-2 removed the MLS test signer). It remains only through `openmls_rust_crypto`.
- [ ] Perf: sign + verify time per message. Baseline Ed25519 on trunk first. Fails above 1 ms on an iPhone 15-class device. Measured on an Apple M5 Pro Mac only (Rust release, `pigeon_core::SigningKeypair`, 2,520 B message, N = 1,000, median of three runs): ML-DSA-65 sign + verify 185 µs (sign 126 µs, verify 57 µs). Ed25519 sign + verify 36 µs. Not yet measured on an iPhone.

## PQ-2. Groups on suite `0x0051`

- [x] Depends on: PQ-1
- [x] Edits: `draft-ietf-mls-pq-ciphersuites` on `openmls_traits`, `openmls_rust_crypto`, and the `openmls_basic_credential` dev-dependency, pins exact. Not on `openmls` itself: its weak sqlite-storage feature edge conflicts with the relay's `rusqlite` in lock resolution, and Pigeon sets leaf capabilities to `0x0051` explicitly. One suite constant in `identity/mls.rs`. The MLS key is ML-DSA-65 (`IdentityPurpose::Mls`. App Keychain account `identity.mls.mldsa65.seed`, the Ed25519 seed left unread). `MAX_MLS_OBJECT_BYTES` stays 4 MiB, 1.6x the largest measured object.
- [x] Builds: every group is created and joined on `0x0051`. A KeyPackage, Welcome, or stored group on any other suite is refused with `Error::UnsupportedCiphersuite`
- [x] Result: group create, add, remove, update, and message round-trip on the PQ suite
- [x] Unit: existing group tests pass on the new suite. A `0x0001` KeyPackage and a `0x0001` Welcome are refused by name (`tests/mls_ciphersuite.rs`). A 128-member size budget runs in `scripts/check.sh`
- [x] Live: `cargo test --manifest-path pigeon-core/Cargo.toml` green. The relay group socket tests run against the ML-DSA-65 relay since PQ-5. The whole workspace passed in PQ-9's `scripts/check.sh --all`.
- [ ] Perf: bytes per message, KeyPackage, Welcome, commit (prototype baseline: 3,411 / 11,012 / 19,034 / 22,192 B). Fails if any exceeds the prototype by 10%. Fails: measured 5,504 / 23,533 / 46,371 / 49,529 B. The prototype was bare OpenMLS. Pigeon adds about 12.5 KB per leaf (root key, binding and member-keys signatures, capability and recovery keys) and the sender's root key in each message.

Sizes, measured with `cargo test --release -p pigeon-core --test group_sizes -- --ignored --nocapture` on an Apple M5 Pro. Sizes are deterministic (ML-KEM and ML-DSA encodings are fixed length), so one run each. "Base" is `feat/pq-migration` before PQ-2 (suite `0x0001`, ML-DSA-65 policy keys). "Steady" is after 9 more commits, when OpenMLS holds its full 8 past epochs.

| Object | Base | `0x0051`, no reduction | PQ-2 |
| --- | --- | --- | --- |
| KeyPackage (TLS) | 5,574 | 18,207 | 23,533 |
| 2-member Welcome | 43,640 | 65,683 | 46,371 |
| 2-member add commit | 43,542 | 68,841 | 49,529 |
| Application message, 21 B text | 2,259 | 5,504 | 5,504 |
| 128-member policy (stored) | 1,686,095 | 1,686,095 | 1,181,011 |
| 128-member Welcome | 2,401,900 | 3,597,705 | 2,601,893 |
| 128-member policy commit | 1,702,470 | 1,858,459 | 186,243 |
| 128-member owner OpenMLS checkpoint, fresh | 20,602,048 | 24,378,526 | 2,547,157 |
| 128-member owner OpenMLS checkpoint, steady | 82,422,956 | 104,443,323 | 6,071,121 |
| 128-member owner client checkpoint, fresh | | | 3,732,189 |
| 128-member owner client checkpoint, steady | | | 7,256,161 |

The reduction is [ADR 0003](../adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md). Floors: a 128-member Welcome cannot go below about 1.65 MB without dropping the root binding (MLS alone is about 6.4 KB per leaf, Pigeon's binding 5.3 KB more). With 8 retained past epochs OpenMLS keeps about 3.3 MB of past member keys, so a steady-state checkpoint stays above about 5.3 MB. The budget test holds the fresh client checkpoint to 5 MB and the steady one to 8 MB.

One policy event and one MLS commit add a whole batch of members, with one Welcome for the batch (policy version 4). The policy checks every member and accepts or refuses the batch whole. The creator's core drops an invitee whose join material fails before it stages the batch and reports it with `GroupInviteeNotAdded`. The core keeps the Welcome once in its checkpoint (`PendingGroupWelcome`) and queues one copy per new member, each in that member's 1:1 chat, as the host acknowledges earlier effects. `CreateGroup` adds the largest batch whose commit and Welcome each fit one MLS object and whose effects plus one Welcome copy fit the free part of the 16 MiB pending-effect budget, measured by building it. Leftover invitees are added in further batches the same way (`tests/group_batched_creation.rs`). Fully populating a 128-member group in-process (M5 Pro, release, one test client per member, coordinator and relay simulated in memory, baseline and this change run back to back):

| | one member per commit | batched |
|---|---:|---:|
| Coordinator commits | 102 (first batch 26, then 101) | 1 |
| Wall time, contacts and `CreateGroup` included | 132.6 s | 78.5 s |
| Owner outbound bytes | 199.6 MB | 335.5 MB |
| Largest single owner effect | 2.46 MB (a Welcome copy) | 2.99 MB (the 127-member add commit) |

Outbound bytes rose with batching because every invitee received its own copy of the full 128-member Welcome (2.6 MB, about 127 × 2.6 MB in all) in its 1:1 chat. [ADR 0005](../adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md) removes that cost: the committing admin deposits each Welcome once on the group relay as a Welcome drop under a random 256-bit locator, and once the relay confirms the deposit sends each new member a locator notice (10.8 KB in a 1:1 chat, or sealed to an invite joiner's reply inbox). The member fetches the drop and joins only if the bytes hash to the notice. Invite joiners, who are not contacts and so had no channel for a Welcome at all, now join. A batch whose commit loses its epoch to another admin's commit goes back to the front of the queue instead of being dropped. The live invite join (`scripts/live-relay-test.sh`, `testPublicInviteJoinOverTheRelay`) also needed three admin-side fixes: effect ids derived from a long host command id passed the 128 bytes an acknowledgement accepts, so the admin's coordinator effect was never acknowledged. The core refused to confirm the relay capability an admin still holds while its capability update is in flight. And the core and relay refused a capability set of fewer than three, so an owner alone could never admit a first member. With them, an invite joiner joins and exchanges group messages both ways, and `testAGroupWhoseWelcomeOutgrowsAMailboxEntryFormsOverTheRelay` creates a 13-member group of contacts in 13 s, whose Welcome (268,311 B by the creation measurement below) cannot fit a 256 KiB mailbox entry. The large case uses contacts because a relay admits 12 invite deposits a minute from one IP, and every session in the live test shares one. The same fill measured with drops (same machine and method, two runs, 69.96 s and 70.25 s. The 13-member test ran beside it in the same process):

| | batched, Welcome per chat | batched, Welcome drop |
|---|---:|---:|
| Coordinator commits | 1 | 1 |
| Wall time, contacts and `CreateGroup` included | 78.5 s | 70.0 s |
| Owner outbound bytes | 335.5 MB | 7.69 MB |
| Largest single owner effect | 2.99 MB (the add commit) | 2.99 MB (the add commit). The drop is 2.6 MB |
| Largest item in a 1:1 chat | 2.6 MB (a Welcome copy) | 10.8 KB (a notice) |

The 7.69 MB is the add commit (2.99 MB), one drop (2.6 MB), 127 notices (1.37 MB, 10.8 KB each), and the relay registration (128 capability keys) with the remaining small effects. Rerun: `cargo test --release -p pigeon-core --test group_batched_creation -- --ignored --nocapture`. The group maximum stays 128.

## PQ-3. 1:1 chats as two-member MLS groups

Design: [ADR 0004](../adr/0004-one-to-one-chats-are-two-member-mls-groups.md), which supersedes ADR 0001. There is no KeyPackage directory: whoever scans a card sends a KeyPackage, and the card owner's core answers with the Welcome.

- [x] Depends on: PQ-2
- [x] Edits: delete `identity/pairwise/` and `vodozemac`. Pairwise transactions open a two-member group from the contact's KeyPackage. Instead of published prekeys, the adder sends one fresh KeyPackage per attempt (no last-resort KeyPackage). The invite mailboxes, which also used Olm, seal with ML-KEM-768 HPKE.
- [x] Builds: first contact, reply, glare (both sides start at once), remove-and-re-add, and lost-state recovery, each with defined behavior. ADR 0001's replay concern is restated for KeyPackages and Welcomes (signed millisecond issue time per peer. Welcome only for the outstanding KeyPackage)
- [x] Result: Alice and Bob exchange messages with no Olm code in the binary
- [x] Unit: each scenario above as a behavioral test in `pigeon-core/tests/pairwise_chats.rs` and `pairwise_recovery.rs`. A replayed KeyPackage and a replayed Welcome are refused. A Welcome from anyone but the scanned member id is refused (`pairwise/mod.rs` unit test). Message ordering (64-message out-of-order window) and duplicate handling covered
- [x] Live: `cargo tree -i vodozemac` finds nothing, and `deny.toml` bans it. CLI to CLI over a local relay in PQ-9: two vaults, `add --mutual`, a message each way, `✓✓` in both histories, matching safety numbers.
- [ ] Perf: time to first message over the relay. Baseline Olm on trunk. Fails above 2x. Fails at core level: measured in process only (release, Apple M5 Pro, 21 runs, median), MLS 6.8 ms (6.2 to 8.9) from adding the contact to the recipient reading the first message, against Olm 2.4 ms (2.2 to 3.5) on `main` for the same request. MLS signs about ten ML-DSA-65 objects on this path (KeyPackage, leaf, binding, commit, GroupInfo, message) at about 0.13 ms each, against one Ed25519 path for Olm. Over a relay the extra Welcome round trip, which needs the recipient online, will dominate. That is not measured. Sizes: card 132 B (Olm card 721 B), KeyPackage envelope 16,400 B, Welcome 28,501 B, first message 3,572 B, steady 21-byte text 3,450 B (Olm first message 1,206 B). Rerun: `cargo test --release -p pigeon-core --test pairwise_sizes -- --ignored --nocapture`.

## PQ-4. Contact card v2 and safety number

PQ-3 did the core side: the card names its owner by member id (the SHA-384 commitment), and the owner's root key arrives in the KeyPackage or Welcome and is checked against it there, so there is no separate bundle fetch. What is left is the app and CLI scan and display flow.

- [x] Depends on: PQ-1
- [x] Edits: card QR carries version (4), member id, mailbox address, display name, and relay hints (`pigeon-core/src/identity/contact.rs`). Safety number derived from the two member ids under `pigeon.safety-number.v2`
- [x] Builds: a root key that does not hash to the scanned member id is refused by the core (KeyPackage and Welcome checks). The app surfaces it as a failed chat, not a silent accept
- [x] Result: a v2 card fits a level-M QR with room to spare (132 B with one relay. Capped at 600 B)
- [x] Unit: wrong member id refused. v1 to v3 card refused with `Error::LegacyContactCard` ("ask the contact to share their card again"). Safety number is symmetric and changes when either key changes
- [ ] Live: scan a v2 QR on a device and verify the contact end to end (PQ-6 app flow)
- [x] Perf: QR payload bytes. Fails above 600 B. 132 B for name "Alice Example" and one relay URL (`a_card_fits_a_qr_code_and_the_safety_number_is_shared`).

## PQ-5. Relay verifies ML-DSA-65

- [x] Depends on: PQ-1
- [x] Edits: `group/protocol.rs:199`, `:215`, `:281`. `coordinator/store.rs`. Replace `ed25519-dalek` with `ml-dsa`
- [x] Builds: capability, challenge, and coordinator checks verify ML-DSA-65. A 32-byte key is rejected as an invalid registration
- [x] Result: the relay holds no classical verification path. `cargo tree -p pigeon-relay -e normal` contains no `ed25519-dalek`.
- [x] Unit: valid, wrong-key, and truncated signatures for each check. Ed25519 registration rejected. Also wrong-domain and Ed25519-size inputs per check, mailbox key/address mismatch, and the cutover of an Ed25519-era state directory.
- [x] Live: `cargo test --manifest-path pigeon-relay/Cargo.toml` green. Docker image builds. CLI registers against it (after PQ-8). PQ-9 reran all three: workspace tests, `docker build -f pigeon-relay/Dockerfile .`, and the CLI two-vault run. Tests and image build done. The image cut over an Ed25519-era state directory and restarted cleanly. CLI registration waits for PQ-8.
- [x] Perf: verifications per second on one core. Baseline Ed25519 on trunk. Fails below 5,000/s. Measured on an Apple M5 Pro (shared, load average 7 to 12), 20,000 verifications of a 127-byte challenge transcript per run, three runs: ML-DSA-65 17,460 to 17,996/s at the workspace release profile, 16,834 to 17,766/s at the image profile (`opt-level = 3`, LTO), and 6,269 to 6,340/s at the image's former size profile (`opt-level = "z"`), which is why the image now builds at `opt-level = 3` (stripped binary 3.6 MB to 5.8 MB). Ed25519 `verify_strict` baseline 49,206 to 50,851/s (43,032 to 43,321/s at the size profile). Rerun: `cargo test --release -p pigeon-relay verify_throughput -- --ignored --nocapture`.

Mailbox addressing (lead decision, 2026-12-04): a relay mailbox address is
`SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`, 32 bytes, so
relay and mesh addressing stay 32 bytes. A subscriber proves ownership with an
`auth` frame carrying the full public key and an ML-DSA-65 signature over the
relay's nonce. The relay checks the key hashes to the address before verifying
(`pigeon-relay/src/mailbox/mod.rs`, `verify_ownership`). Every client must adopt
the same rule: the CLI's `auth` frame (done in PQ-8, through core's
`mailbox_address`). The app's `RelayTransport`, `PairwiseRelayProtocol`,
`GroupInviteRelayProtocol`, `SharedMailboxConfig`, and the extension's
`MailboxDrainer` (PQ-6). `pigeon-core` exposes invite inbox keys but computes no
address, so one shared helper there would keep the FFI and CLI from drifting.

Mailbox challenge (PQ-5c): the key signs
`"pigeon/mailbox-challenge/v1" || nonce`, not the raw nonce, so a relay cannot
get a mailbox key's signature over bytes that could pass as another Pigeon
signature. `pigeon-core`'s `mailbox_challenge_transcript` builds it, and
`SigningKeypair::sign_mailbox_challenge` (invite and reply inboxes, the CLI)
signs it. The relay keeps its own copy in `mailbox/mod.rs` so its runtime does
not link `pigeon-core`. A cross-test checks the two byte for byte and that a
core signature verifies at the relay. The transcript leaves out the address,
which the key already fixes, and the relay's origin, which the relay does not
reliably know behind a TLS proxy. Relay mailbox protocol 5 is the only
version. Version 4 clients receive `incompatible`. The app's root-key signer
(`RelayTransport`, `MailboxDrainer`) adopts it in PQ-6. The CLI's `hello`
range in PQ-8.

Relay memory (PQ-5b): an authenticated group socket reserves frame bytes beyond
its 521 KiB pre-auth limit from one relay-wide budget,
`PIGEON_RELAY_MAX_INBOUND_BYTES` (default 256 MiB), and is closed after waiting
5 seconds for it. Worst case for partly received messages at 1,024 connections
drops from 1,024 × 5.73 MiB ≈ 5.73 GiB to 1,024 × 525 KiB + 256 MiB ≈ 781 MiB.
`MAX_MLS_OBJECT_BYTES` stays 4 MiB: the largest measured object is a 2.60 MB
128-member Welcome, 1.5x of that is 3.72 MiB, and the relay limit must match
`pigeon-core`'s.

## PQ-6. FFI, Swift facade, app, extension

- [x] Depends on: PQ-3, PQ-4, PQ-5
- [x] Edits: (UniFFI Olm types dropped in PQ-3) `CoreIdentityProvider` and `MailboxDrainer` hold CryptoKit `MLDSA65` keys from 32-byte seeds in the same `ThisDeviceOnly` Keychain slots. `IdentityMoveChannel` uses `MLKEM768`. `IdentityKey` and the coordinator-key checks take ML-DSA-65 keys. QR scan and show flow for the v4 card (no bundle fetch: the root key arrives in the chat)
- [x] Builds: on first launch after upgrade the app finds a classical identity, shows a full-screen notice that contacts must be re-verified, and creates the PQ identity only after the user confirms (never silently)
- [x] Result: no `Curve25519` or `P256` protocol keys remain in app sources
- [x] Unit: Swift test that a CryptoKit `MLDSA65` signature verifies in Rust and the reverse. Keychain seed round-trip. The upgrade notice blocks until confirmed
- [ ] Live: two simulators pair by QR, exchange messages, form a group. locked-device delivery still works for running-app, cold-relaunch, and extension-spool paths
- [ ] Perf: notification extension memory peak while spooling a 22 KB commit. Fails above the extension's 24 MB budget minus 25%

PQ-6a (relay plumbing) landed the relay half: the app, the notification service extension, and invite inboxes speak mailbox protocol 5 (32-byte address, `auth` with the full ML-DSA-65 key, signature over `"pigeon/mailbox-challenge/v1" || nonce`). The extension reads `identity.root.mldsa65.seed` and signs with CryptoKit `MLDSA65`. Groups speak relay protocol 8 with ML-DSA-65 coordinator, capability, and controller keys and the relay's 5.7 MiB frame cap. No `Curve25519` or `P256` remains in `Core/Transport`, `Core/Session`, `Core/Notifications`, `Pigeon/Shared`, or the extension. Live, against a local relay behind TLS (in-process harness, two app sessions with their real transports, the extension's `MailboxDrainer` compiled in, not committed): pairing by pasted v4 card link, messages both ways, group creation and a group message, and an extension drain that spools, acks, and is applied once after "unlock". A public-invite join stalls after the joiner's material reaches the admin: the admin's add commit never reaches the coordinator. Two causes, both in code that `main` shares: the admin refused the relay's receipt for its own add commit because the receipt's request id ("<effect id>:receipt", 145 bytes) passed the core's 128-byte limit, so the transport resubmitted forever (fixed). And the core sends a Welcome only inside a 1:1 chat, so it holds the Welcome for a joiner who is not the admin's contact forever (open at the time. Closed by Welcome drops,
[ADR 0005](../adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)). `scripts/live-relay-test.sh` reproduces both. The relay's default `PIGEON_INVITE_MAX_ENTRY_BYTES` (16 KiB) also refused the joiner's material, which carries a 23.5 KB KeyPackage. The run used 96 KiB. The default is now 87,384 bytes, the base64 length of the core's 64 KiB invite envelope limit. The joiner's material measures 48,499 bytes (64,668 as base64) in `invite_envelopes_fit_the_invite_ciphertext_limits`. Identity migration UX, identity move, and the QR flows are PQ-6b. Perf is not measured.

PQ-6b (identity cutover): `IdentityManager` holds only the ML-DSA-65 root. `IdentityKey` and the fingerprint helpers are gone. An install with the Ed25519 root (`identity.ed25519.private`) and container evidence starts at `IdentityUpgradeView` and builds no services, so nothing is sent with classical keys. The screen says what is erased (contacts, chats, message history, groups, display name), what is kept (relay list, app settings), and that contacts must add each other again and recompare safety numbers. History is not kept: it is keyed by classical contact ids, and no screen could open it. Only "Create New Identity", then the destructive confirmation, then device-owner authentication runs the reset, which is a Clean Slate that also deletes the Ed25519 root and the classical MLS and group seeds. "Not Now" pauses with nothing deleted. The pure `IdentityUpgradeFlow` holds the order. A device with no passcode skips the authentication prompt, because its DEK is already stored ungated. The identity move uses an ML-KEM-768 handshake (source sends a 1,184 B encapsulation key, destination returns a 1,088 B ciphertext, v2 HKDF labels). Archive format 2 carries the ML-DSA root seed and only ML-DSA scoped seeds, and refuses format 1. Retirement receipts are ML-DSA-65. A 65-byte P-256 hello is refused with an "update both phones" message. The group invite share sheet shows only the link, not a QR: a public invite ticket measured 5,239 B (`client_group_invites`, one run, deterministic), so its link is about 7,020 B, three times the 2,331 B byte capacity of a version 40 QR at level M. Pigeon has no short invite reference yet. A device move staged or prepared with classical keys (an unversioned stage marker, or a source record naming a 32-byte key) also leads to the notice, which says the move is cancelled, even on a receiving phone with no identity of its own. The confirmed reset discards it. The reset also empties the extension's mailbox spool: its envelopes are addressed to the replaced identity, and the extension acked each to its relay only after spooling it, so they are dropped, not redelivered. Live: a simulator with a classical install from `main` that had a group. After installing this build, it showed the notice, the paused state, the confirmation, and the failure state after cancelled authentication. The process logged no Multipeer, Network, URLSession, or Bluetooth activity. Completing the reset there needs the simulator's passcode, which was not entered. My card, scan, paste, the v1 to v3 card error, and the safety number were rendered from the real views in the hosted test app with two in-memory sessions, not tapped through in the simulator. Two-simulator pairing by QR, locked-device paths, and extension memory remain open.

## PQ-7. Mesh budget for PQ sizes

- [x] Depends on: PQ-2
- [x] Edits: the limits live in `pigeon-mesh/src/limits.rs`. `pigeon-mesh/src/reassembly.rs` holds one source-aware `Reassembler` (it replaces the app's `ReassemblyPool`). The FFI exports `mesh_limits()`, and `PeerTransport` reads the fragment header size from it instead of a Swift copy
- [x] Builds: the measured PQ-2 objects (a 49.5 KB commit and a 23.5 KB KeyPackage, not the 22 KB and 11 KB this item assumed) travel the mesh within the size, count, and idle-time limits. Checked in unit tests, not on devices.
- [ ] Result: group setup works over BLE alone. Not met: the mesh limits admit small-group setup, but the app does not send group traffic over the mesh at all (`SessionManager.handleInbound` drops `.groupMls`), so groups still need a relay.
- [x] Unit: `pigeon-mesh/tests/pq_object_budget.rs` fragments and reassembles every mesh-capable object below at a 182 B value length and refuses the two relay-only ones at the sender. `reassembly.rs` tests that a lost fragment expires after 30 s and frees its bytes, that concurrent near-limit messages from 20 sources stay within 4 MiB, and that the per-source and total counts hold
- [ ] Live: two devices in airplane mode with Bluetooth exchange a message and form a group. Not run: no BLE hardware here, and see Result.
- [ ] Perf: time to deliver a 3.4 KB message over one BLE hop. Baseline 166 B message on trunk. Fails above 1.5 s. Not measured. Guess: a 5.5 KB message is 24 fragments at a 244 B value length, about 0.7 s at 30 ms per fragment (1.0 s at 182 B). The 166 B baseline is 2 fragments, about 0.06 s.

Fragment counts and reassembly heap, from `cargo test --release -p pigeon-mesh --test pq_object_budget -- --ignored --nocapture` on an Apple M5 Pro. "Mesh B" is the core object plus 84 B of mesh framing (18 B packet header, 66 B session envelope). A fragment carries the value length minus its 7 B header, capped at the app's 503 B ceiling. Counts are exact. Heap is peak bytes allocated while decoding and reassembling at 182 B, counted by a global allocator in the test (malloc rounding not included). It is deterministic: two runs gave identical numbers. It is about 2.27x the message: the stored fragment payloads, about 48 B of map and `Vec` overhead per fragment, and the assembled copy. Seconds are a **guess**, not a measurement: one write-with-response per 30 ms iOS connection interval, one hop, no retries. Notifications (peripheral to central) need no response and may be faster.

| Object | Mesh B | 182 B: fragments / s | 244 B: fragments / s | 512 B: fragments / s | Heap at 182 B |
| --- | --- | --- | --- | --- | --- |
| Application message, 21 B text | 5,588 | 32 / 1.0 | 24 / 0.7 | 12 / 0.4 | 13,692 |
| KeyPackage | 23,617 | 135 / 4.0 | 100 / 3.0 | 47 / 1.4 | 56,086 |
| 2-member Welcome | 46,455 | 266 / 8.0 | 197 / 5.9 | 93 / 2.8 | 110,210 |
| 2-member add commit | 49,613 | 284 / 8.5 | 210 / 6.3 | 99 / 3.0 | 116,526 |
| 32-member add commit | 92,944 | 532 / 16.0 | 393 / 11.8 | 185 / 5.5 | 220,084 |
| 128-member policy commit | 186,327 | 1,065 / 31.9 | 787 / 23.6 | 371 / 11.1 | 440,642 |
| 12-member Welcome | 248,103 | 1,418 / 42.5 | 1,047 / 31.4 | 494 / 14.8 | 564,194 |
| 13-member Welcome | 268,395 | 1,534 / 46.0 | 1,133 / 34.0 | 534 / 16.0 | refused |
| 128-member Welcome | 2,601,977 | 14,869 / 446.1 | 10,979 / 329.4 | 5,173 / 155.2 | refused |

Welcome and add-commit sizes by group size, measured once on suite `0x0051` with a throwaway test over `GroupEngine::create` and `stage_candidate(Add)` (not committed. Sizes are deterministic). A creation Welcome grows by 20,292 B per member: 2 members 45,099. 4: 85,683. 8: 166,851. 12: 248,019. 13: 268,311. 16: 329,189. 32: 653,861. Adding one member to a group of 2, 8, 16, or 32 gives a commit of 51,924, 61,536, 72,374, or 92,860 B.

Decisions (all in `pigeon-mesh/src/limits.rs`, read by the app through `mesh_limits()`):

- **Largest mesh message: 256 KiB**, unchanged. It admits every commit measured, the largest being a 128-member policy commit (186 KB), so a member reachable only over BLE can follow any group's commits. It admits a Welcome for up to 12 members. A Welcome for 13 or more, including the 128-member one (2.6 MB, about 5.5 minutes per hop at the guessed rate), is refused by the `Fragmenter` with `MessageTooLarge` (FFI `MeshError.TooLarge`) before any airtime is spent. The relay carries it.
- **Incomplete messages: 8 per source, 128 in total.** A sender writes one message's fragments back to back, so a live link has one in flight. The count cap also bounds empty-payload partials, which the byte cap cannot.
- **Buffered fragment payload: 4 MiB in total**, unchanged: one full-size message from each of 16 links. The oldest incomplete message is evicted first. At the measured overhead this is about 5.6 MB of heap at worst (inferred).
- **Idle expiry: 30 s** without a fragment drops an incomplete message and frees its bytes. A live link either delivers within one connection interval or hits its supervision timeout (at most 6 s on iOS) and disconnects, which already drops that link's partials. The app's 5 s sweep calls `expire()`, and every ingest expires first.
- The per-fragment floor (150 B) and ceiling (503 B) stay in `BluetoothConstants`: they are CoreBluetooth facts, not mesh rules.

## PQ-8. CLI

- [x] Depends on: PQ-3, PQ-4
- [x] Edits: ML-DSA identity seed (PQ-1). rustls `aws-lc-rs` provider offering only `X25519MLKEM768`, with a named error when a relay cannot negotiate it. Vault format 2 (header version, sealed-file magic `PGV2`, associated-data prefix `pigeon-cli.vault.v2:`) that refuses format 1. Relay mailbox protocol 5 (PQ-5c's challenge domain) with typed frames (`pigeon-cli/src/relay/wire.rs`) and a 257 KiB inbound frame limit, the relay's mailbox frame limit
- [ ] Builds: the CLI offers `X25519MLKEM768` in its TLS handshake and talks to the PQ relay and the PQ app. TLS and relay done. The app side waits for PQ-6.
- [ ] Result: `pigeon` interoperates with the app on the new protocol. CLI to CLI works over a local relay. CLI to app waits for PQ-6.
- [x] Unit: seal v2 round-trip. Format 1 header refused with a re-init message. A `PGV1` sealed file does not open. Client frames match the relay's JSON. Malformed relay frames (short nonce, oversized ciphertext, bad ids) refused. Relay error text stripped of control characters. `X25519MLKEM768` is the provider's only group. A handshake-failure alert is reported as missing post-quantum TLS
- [x] Live: two vaults against a local `pigeon-relay`: init, card, `add --mutual`, send and listen both ways, `✓✓` in both histories. Bad relay URL refused. Relay down gives 1, 2, 4, 8, 16 s backoff and a queued message that goes out when the relay returns. Format 1 vault refused. ClientHello captured with OpenSSL 3.6.3 `s_server -trace`: `supported_groups` and `key_share` carry only `X25519MLKEM768`. A server offering it negotiates it. A server offering only `X25519` fails with "no suitable key share" and the CLI reports `relay localhost:18444 does not offer post-quantum TLS (X25519MLKEM768)`.
- [x] Perf: n/a. Size cost of aws-lc-rs: release `pigeon` binary 7.92 MB with `ring` to 9.42 MB (+1.49 MB), Apple M5 Pro, `cargo build --release --locked -p pigeon-cli`, both builds in fresh target directories. aws-lc-sys builds without CMake (checked with CMake off `PATH`). It needs a C compiler.

## PQ-9. Bans, docs, cleanup

- [x] Depends on: all
- [x] Edits: `deny.toml` bans `vodozemac`, `ed25519-dalek`, `x25519-dalek`, `curve25519-dalek`, `p256`, and `ring` as direct dependencies of workspace crates. The wrappers allowed to pull them in are `openmls_rust_crypto`, `openmls_basic_credential` (tests), `hpke-rs-rust-crypto`, `x-wing`, `ed25519-dalek`, `x25519-dalek`, `rustls`, and `rustls-webpki`, from `cargo tree -i <crate> --depth 1`. The unused workspace `ed25519-dalek` entry is gone. `scripts/check-swift-classical-crypto.sh` refuses `Curve25519.`, `P256.`, `P384.`, and `P521.` in tracked Swift. Every doc describes the post-quantum system. Classical names remain only as history, refusal, or background.
- [x] Builds: `scripts/check.sh` runs `cargo deny check bans licenses sources` and the Swift check. CI runs both (`cargo-deny` job in `rust.yml`, a SwiftLint-job step in `swift.yml`)
- [x] Result: docs describe the PQ protocol and the two exceptions (SECURITY_MODEL §5.1, SECURITY_REVIEW, ADR 0002)
- [x] Unit: `cargo deny check bans` passes. Adding `ed25519-dalek` to `pigeon-core` and `ring` to `pigeon-cli` in a scratch change fails it with `error[banned]` for each, reverted. The Swift check passes, and fails on a `Curve25519.Signing` line in `Vault.swift` and a `P256.KeyAgreement` line in `MailboxSpool.swift`, reverted.
- [x] Live: at PQ-9's head: `scripts/check.sh --all` green (416 Rust tests, 0 failed. 22 Swift FFI tests. iOS device build). The signed app suite on an iPhone 17 Pro Max simulator, 288 passed, 0 failed, 3 skipped (the opt-in live relay tests). `scripts/live-relay-test.sh`, 3 of 3 passed. The CLI two-vault run against a local relay. `docker build -f pigeon-relay/Dockerfile .`. `uv run --group docs zensical build --strict` and the nav check (21 pages). `mkdocs` was replaced by Zensical before this PR.
- [x] Perf: n/a

Since PQ-9, `scripts/check.sh` and the `cargo-deny` job in `rust.yml` run `cargo deny check advisories bans licenses sources`. `deny.toml` ignores RUSTSEC-2026-0387 and RUSTSEC-2026-0620 with a reason for each. The others were fixed. At PQ-9 the advisory check failed and ran nowhere: RUSTSEC-2026-0385 (`ctutils` 0.4.2, in HKDF for HPKE), RUSTSEC-2026-0486 (`rustix` 1.1.5, build-time), RUSTSEC-2026-0387 (`crypto-bigint` 0.5.5 under `p256`), RUSTSEC-2026-0620 (`curve25519-dalek` 4.1.3 and 5.0.0, AVX-512 backend), and RUSTSEC-2026-0592 (`url` 2.5.8 in the relay). The first two have semver-compatible fixes. The rest need a decision. `docs/security/OPENMLS_REVIEW.md` makes a clean advisory check a release gate.

## Release checklist

Every box still open above after 2.0.0, and what closes it:

- PQ-1 Unit: run the NIST ACVP ML-DSA-65 vectors against `ml-dsa`.
- PQ-1 Perf: measure ML-DSA-65 sign and verify on an iPhone 15-class device (limit 1 ms).
- PQ-2 Perf: the owner accepts the measured sizes (5,504 / 23,533 / 46,371 / 49,529 B), which exceed the prototype by more than 10% for the reason given in PQ-2.
- PQ-3 Perf: measure time to first message over a relay with the recipient online. in-process MLS is 2.8x Olm.
- PQ-4 Live: scan a v4 QR on a device and verify the contact end to end.
- PQ-6 Live: two devices or simulators pair by QR and form a group. locked-device delivery works for the running-app, cold-relaunch, and extension-spool paths.
- PQ-6 Perf: notification extension memory peak while spooling a large commit, against 75% of its 24 MB budget.
- PQ-7 Result and Live: group traffic over BLE, which the app does not send at all today. Two devices in airplane mode exchange a 1:1 message.
- PQ-7 Perf: time to deliver a 3.4 KB message over one BLE hop (limit 1.5 s).
- PQ-8 Builds and Result: a CLI-to-app exchange over a relay.

## Unproven

- `ml-dsa` (RustCrypto) is unaudited. Cross-checks against CryptoKit and NIST vectors are the interim evidence.
- The suite `0x0051` code points are provisional. A final RFC with other values means another clean break.
- BLE delivery time and extension memory are guesses until PQ-6 and PQ-7 measure them on devices.
