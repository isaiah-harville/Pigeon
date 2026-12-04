# Post-quantum migration plan

Goal: every asymmetric primitive Pigeon controls is ML-KEM-768 or ML-DSA-65,
with no classical component. Anything classical is a defect. Decision and
trade-offs: [ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md).

## What changes

| Area | Today | After |
| --- | --- | --- |
| 1:1 chats | Olm (`vodozemac`, Curve25519) | Two-member MLS group, suite `0x0051` |
| Groups | MLS `0x0001` (X25519, Ed25519, AES-128) | MLS `0x0051` (ML-KEM-768, ML-DSA-65, AES-256) |
| Root, MLS, capability, recovery, coordinator keys | Ed25519 | ML-DSA-65 (CryptoKit in the app, `ml-dsa` in Rust) |
| Identity move | P-256 key agreement | ML-KEM-768 (CryptoKit) |
| Contact card / QR | Full bundle in the QR | SHA-384 commitment + relay hints; bundle fetched and checked |
| Safety number | Over Ed25519 keys | Over SHA-384 of the ML-DSA-65 root key |
| Relay auth | Ed25519 verify | ML-DSA-65 verify; Ed25519 registrations rejected |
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
| PQ-3 | 1:1 chats as two-member MLS; delete Olm | PQ-2 | `pigeon-core/src/identity/pairwise/` (deleted), `client/transaction/pairwise*`, `wire/`, `proto/` |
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
- [x] Edits: replace `ed25519-dalek` with `ml-dsa` (pinned exact) in `pigeon-core`; one `SigningPublicKey` type for every purpose; protobuf key/signature fields become length-checked bytes (1,952 B key, 3,309 B signature)
- [ ] Builds: root, MLS credential, capability, recovery, and coordinator signatures are ML-DSA-65 with the existing domain-separation strings; checkpoint version bumps and an older checkpoint is refused with a named error. Done except the MLS credential key, which moves with suite `0x0051` in PQ-2.
- [ ] Result: the core cannot construct or accept an Ed25519 key. Holds for every key except the MLS credential key (PQ-2).
- [ ] Unit: sign/verify per purpose; wrong-purpose signature rejected; truncated key and signature rejected; old checkpoint refused; NIST ACVP ML-DSA-65 vectors pass. Done except the ACVP vectors; a CryptoKit-to-Rust test in both directions covers interop meanwhile.
- [ ] Live: `cargo test --manifest-path pigeon-core/Cargo.toml` green; `cargo tree -p pigeon-core -i ed25519-dalek` finds nothing. Tests are green and `pigeon-core` has no direct `ed25519-dalek` dependency; it remains through `openmls_rust_crypto`, `vodozemac` (PQ-3), and the MLS test signer (PQ-2).
- [ ] Perf: sign + verify time per message; baseline Ed25519 on trunk first; fails above 1 ms on an iPhone 15-class device. Measured on an Apple M5 Pro Mac only (Rust release, `pigeon_core::SigningKeypair`, 2,520 B message, N = 1,000, median of three runs): ML-DSA-65 sign + verify 185 µs (sign 126 µs, verify 57 µs); Ed25519 sign + verify 36 µs. Not yet measured on an iPhone.

## PQ-2. Groups on suite `0x0051`

- [ ] Depends on: PQ-1
- [ ] Edits: enable `draft-ietf-mls-pq-ciphersuites` on the three OpenMLS crates; suite constant at `identity/mls.rs:19`; `MAX_MLS_OBJECT_BYTES` sized for 22 KB commits
- [ ] Builds: every group is created and joined on `0x0051`; a KeyPackage or Welcome on any other suite is refused
- [ ] Result: group create, add, remove, update, and message round-trip on the PQ suite
- [ ] Unit: existing group tests pass on the new suite; a `0x0001` KeyPackage is rejected with a named error
- [ ] Live: `cargo test --manifest-path pigeon-core/Cargo.toml` and `pigeon-relay` group socket tests green
- [ ] Perf: bytes per message, KeyPackage, Welcome, commit (prototype baseline: 3,411 / 11,012 / 19,034 / 22,192 B); fails if any exceeds the prototype by 10%

## PQ-3. 1:1 chats as two-member MLS groups

- [ ] Depends on: PQ-2
- [ ] Edits: delete `identity/pairwise/` and `vodozemac`; pairwise transactions open a two-member group from the contact's KeyPackage; prekey bundles become published KeyPackages (one last-resort KeyPackage plus one-time ones)
- [ ] Builds: first contact, reply, glare (both sides start at once), remove-and-re-add, and lost-state recovery, each with defined behavior; ADR 0001's replay concern is restated for KeyPackage reuse
- [ ] Result: Alice and Bob exchange messages with no Olm code in the binary
- [ ] Unit: each scenario above as a behavioral test in `pigeon-core/tests/`; a replayed Welcome is refused; message ordering and duplicate handling unchanged
- [ ] Live: `cargo tree -i vodozemac` finds nothing; CLI-to-CLI exchange over a local relay (after PQ-8) round-trips
- [ ] Perf: time to first message (KeyPackage fetch + Welcome) over the relay; baseline Olm on trunk; fails above 2x

## PQ-4. Contact card v2 and safety number

- [ ] Depends on: PQ-1
- [ ] Edits: card QR carries version, SHA-384 of the full bundle, display name, and relay hints; full bundle fetched over relay or mesh and checked against the commitment; safety number derived from SHA-384 of each root key with explicit domain separation
- [ ] Builds: a bundle that does not match the scanned commitment is refused and shown as a failed verification, never silently accepted
- [ ] Result: a v2 card fits a level-M QR with room to spare
- [ ] Unit: commitment mismatch refused; v1 card refused with a "re-pair" message; safety number is symmetric and changes when either key changes
- [ ] Live: scan a v2 QR on a device and verify the contact end to end
- [ ] Perf: QR payload bytes; fails above 600 B

## PQ-5. Relay verifies ML-DSA-65

- [x] Depends on: PQ-1
- [x] Edits: `group/protocol.rs:199`, `:215`, `:281`; `coordinator/store.rs`; replace `ed25519-dalek` with `ml-dsa`
- [x] Builds: capability, challenge, and coordinator checks verify ML-DSA-65; a 32-byte key is rejected as an invalid registration
- [x] Result: the relay holds no classical verification path. `cargo tree -p pigeon-relay -e normal` contains no `ed25519-dalek`.
- [x] Unit: valid, wrong-key, and truncated signatures for each check; Ed25519 registration rejected. Also wrong-domain and Ed25519-size inputs per check, mailbox key/address mismatch, and the cutover of an Ed25519-era state directory.
- [ ] Live: `cargo test --manifest-path pigeon-relay/Cargo.toml` green; Docker image builds; CLI registers against it (after PQ-8). Tests and image build done; the image cut over an Ed25519-era state directory and restarted cleanly. CLI registration waits for PQ-8.
- [x] Perf: verifications per second on one core; baseline Ed25519 on trunk; fails below 5,000/s. Measured on an Apple M5 Pro (shared, load average 7 to 12), 20,000 verifications of a 127-byte challenge transcript per run, three runs: ML-DSA-65 17,460 to 17,996/s at the workspace release profile, 16,834 to 17,766/s at the image profile (`opt-level = 3`, LTO), and 6,269 to 6,340/s at the image's former size profile (`opt-level = "z"`), which is why the image now builds at `opt-level = 3` (stripped binary 3.6 MB to 5.8 MB). Ed25519 `verify_strict` baseline 49,206 to 50,851/s (43,032 to 43,321/s at the size profile). Rerun: `cargo test --release -p pigeon-relay verify_throughput -- --ignored --nocapture`.

Mailbox addressing (lead decision, 2026-12-04): a relay mailbox address is
`SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`, 32 bytes, so
relay and mesh addressing stay 32 bytes. A subscriber proves ownership with an
`auth` frame carrying the full public key and an ML-DSA-65 signature over the
relay's nonce; the relay checks the key hashes to the address before verifying
(`pigeon-relay/src/mailbox/mod.rs`, `verify_ownership`). Every client must adopt
the same rule: the CLI's `mailbox_address` (plain SHA-256 today) and its `auth`
frame (PQ-8); the app's `RelayTransport`, `PairwiseRelayProtocol`,
`GroupInviteRelayProtocol`, `SharedMailboxConfig`, and the extension's
`MailboxDrainer` (PQ-6). `pigeon-core` exposes invite inbox keys but computes no
address, so one shared helper there would keep the FFI and CLI from drifting.

## PQ-6. FFI, Swift facade, app, extension

- [ ] Depends on: PQ-3, PQ-4, PQ-5
- [ ] Edits: UniFFI surface drops Olm types; `CoreIdentityProvider` and `MailboxDrainer` hold CryptoKit `MLDSA65` keys from 32-byte seeds in the same `ThisDeviceOnly` Keychain slots; `IdentityMoveChannel` uses `MLKEM768`; `IdentityKey` and the coordinator-key checks take ML-DSA-65 keys; QR scan flow fetches the bundle
- [ ] Builds: on first launch after upgrade the app finds a classical identity, shows a full-screen notice that contacts must be re-verified, and creates the PQ identity only after the user confirms (never silently)
- [ ] Result: no `Curve25519` or `P256` protocol keys remain in app sources
- [ ] Unit: Swift test that a CryptoKit `MLDSA65` signature verifies in Rust and the reverse; Keychain seed round-trip; the upgrade notice blocks until confirmed
- [ ] Live: two simulators pair by QR, exchange messages, form a group; locked-device delivery still works for running-app, cold-relaunch, and extension-spool paths
- [ ] Perf: notification extension memory peak while spooling a 22 KB commit; fails above the extension's 24 MB budget minus 25%

## PQ-7. Mesh budget for PQ sizes

- [ ] Depends on: PQ-2
- [ ] Edits: reassembler limits in `fragment.rs`; fragment budget in `PeerTransport.swift`
- [ ] Builds: a 22 KB commit and an 11 KB KeyPackage travel the mesh within TTL and reassembly limits
- [ ] Result: group setup works over BLE alone
- [ ] Unit: fragment and reassemble 3.4 KB, 11 KB, 22 KB at a 182 B MTU; a lost fragment expires cleanly
- [ ] Live: two devices in airplane mode with Bluetooth exchange a message and form a group
- [ ] Perf: time to deliver a 3.4 KB message over one BLE hop; baseline 166 B message on trunk; fails above 1.5 s

## PQ-8. CLI

- [ ] Depends on: PQ-3, PQ-4
- [ ] Edits: ML-DSA identity seed; rustls `aws-lc-rs` provider with `prefer-post-quantum`; sealed-file format v2 that refuses v1
- [ ] Builds: the CLI offers `X25519MLKEM768` in its TLS handshake and talks to the PQ relay and the PQ app
- [ ] Result: `pigeon` interoperates with the app on the new protocol
- [ ] Unit: seal v2 round-trip; v1 file refused with a re-init message
- [ ] Live: drive the CLI with **control-cli** against a local relay; packet capture shows the `X25519MLKEM768` group in ClientHello
- [ ] Perf: n/a

## PQ-9. Bans, docs, cleanup

- [ ] Depends on: all
- [ ] Edits: `deny.toml` bans `ed25519-dalek`, `x25519-dalek`, `curve25519-dalek`, `vodozemac`, `p256` as direct dependencies; `SECURITY_MODEL.md`, `HOW_IT_WORKS.md`, `host-a-relay.md` (proxy PQ TLS config), `terminal-client.md`, `CHANGELOG.md`; drop the vodozemac section of `AGENTS.md`
- [ ] Builds: CI fails if a classical asymmetric crate comes back
- [ ] Result: docs describe the PQ protocol and the two exceptions
- [ ] Unit: `cargo deny check` green; adding `ed25519-dalek` to a scratch branch fails it
- [ ] Live: every command in the AGENTS.md test list green; `mkdocs build --strict` green
- [ ] Perf: n/a

## Unproven

- `ml-dsa` (RustCrypto) is unaudited. Cross-checks against CryptoKit and NIST vectors are the interim evidence.
- The suite `0x0051` code points are provisional. A final RFC with other values means another clean break.
- BLE delivery time and extension memory are guesses until PQ-6 and PQ-7 measure them on devices.
