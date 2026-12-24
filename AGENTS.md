# AGENTS.md

## Project Mission

Pigeon is a secure messaging application that delivers over federated relays. It
should keep messages private from every relay while still making peer identity
and verification understandable to ordinary users.

Security is a product requirement, not a later polish step. Favor boring,
auditable code over clever abstractions.

## Licensing Policy

Keep the reusable protocol, cryptography, and relay packages open source
and copyleft. The SDK path (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`,
`pigeon-client`, `sdks/python/`, `proto/`, and the `formal/` models) is
`MPL-2.0`, so closed apps can embed Pigeon while changes to Pigeon's own
files stay open.
`pigeon-relay`, `pigeon-cli`, and the test-only `pigeon-e2e` are
`AGPL-3.0-only`, so a modified relay offered as a network service must publish
its source. See
[ADR 0007](docs/adr/0007-the-sdk-path-is-mpl-2-0.md). New source files in an
MPL-2.0 path carry `// SPDX-License-Identifier: MPL-2.0` (`#` in Python). The iOS app and
app-specific code are source-available but not open source; commercial use,
redistribution as an app, and App Store/TestFlight publication require
permission from the Pigeon maintainers.

## Current Architecture

The repo has the **app** (`apps/ios/`), a seven-crate Rust workspace under
`crates/` (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-relay`,
`pigeon-client`, `pigeon-cli`, and the test-only `pigeon-e2e`), the SDK
packages (`sdks/swift/`, `sdks/python/`), and `apps/ios/PigeonFFI/`, the thin
Swift package that reads what earlier versions of the app stored. A
new crate goes in `crates/`, and a new SDK in `sdks/<language>/`
([ADR 0021](docs/adr/0021-crates-apps-and-sdks-each-have-a-directory.md)). The Xcode project uses file-system-synchronized
groups (auto-include).

The messaging core is `pigeon-core`. Every chat, 1:1 or group, is an MLS group
on suite `0x0051` run by OpenMLS; a 1:1 chat is a group of two (see
[ADR 0004](docs/adr/0004-one-to-one-chats-are-two-member-mls-groups.md)). The iOS app reaches it through the `pigeon-ffi` UniFFI bridge,
packaged in the `PigeonClientSDK` XCFramework. The shared protobuf wire schema lives
under `crates/pigeon-core/proto/pigeon/wire/v1/`, inside the crate so it ships in
the crates.io package; `crates/pigeon-ffi/build-xcframework.sh` generates the
Swift types from the same files. The golden relay frames (mailbox protocols 5
and 6, group relay protocols 9 and 10) live under `proto/relay/`; the relay and `pigeon-client`
both test against them, so change a frame in both at
once. The golden chat content that apps write lives in `proto/content/app.json`;
`pigeon-client` checks it. The golden device lists a host's directory server tests against live under
`proto/directory/`; `crates/pigeon-core/tests/device_list_corpus.rs` checks them, and the two
sample servers sign the same bytes: `proto/directory/go/` in Go and
`sdks/python/tests/directory_server.py` in Python. The old Swift `PigeonCrypto` package has been
deleted; do not reintroduce it.

- `apps/ios/` contains the SwiftUI app and Xcode project (`apps/ios/Pigeon.xcodeproj`,
  scheme `Pigeon`). Source lives under `apps/ios/Pigeon/`, split into `Core/`
  (model/logic) and `Features/` (SwiftUI views).
- `crates/pigeon-core/` is a Rust workspace crate (`MPL-2.0`) — the messaging
  core. It runs 1:1 and group chats as OpenMLS groups and adds Pigeon's root
  binding to each leaf: the ML-DSA-65 root key, whose SHA-384 member id names
  the contact. A 1:1 chat opens with a KeyPackage and a Welcome.
- `crates/pigeon-ffi/` is the UniFFI crate (the only crate that links UniFFI, so
  `pigeon-core` and `pigeon-mesh` stay binding-free). `build-xcframework.sh`
  builds the Apple static libs with the `sdk` and `history` features, generates the Swift
  bindings + protobuf, and assembles
  `sdks/swift/PigeonClientSDKBindings.xcframework`, the one XCFramework that the
  app and other SDK hosts link. The feature adds bindings for `pigeon-client`
  (`src/sdk/`), which run the app's messaging. `history` adds `src/sdk/history/`,
  which the Pigeon app does not call. On Apple
  platforms it links the system's SQLite. The app uses `FfiClient` only to hand over the
  state of versions before 2.6.0
  ([the app on the SDK](docs/design/app-on-sdk.md)). The XCFramework and generated bindings are build artifacts
  (gitignored) — regenerate them, don't commit them.
- `apps/ios/PigeonFFI/` is a small Swift package (module `PigeonFFI`) over the
  bindings in `PigeonClientSDK`. It reads the group events that the core of
  versions before 2.6.0 still holds (`PigeonCoreClient`), contact cards, and
  the attachment pointers in stored history. Send and receive through the SDK,
  not through this package.
- `sdks/swift/` (`MPL-2.0`) is the Swift package other apps embed
  (module `PigeonClientSDK`): `PigeonClientSDKBindings.xcframework` plus a thin
  facade (`updates`, `drainEvents`, `KeychainPassphrase`, `KeyDirectory`,
  `HistoryStore`) over `MessagingClient`. `HostKeyedVault`, `KeychainVaultKey`, and `KeychainIdentity`
  are for an app that holds its own keys
  ([ADR 0022](docs/adr/0022-a-host-may-hold-the-vault-key-and-the-identity-keys.md)). `BackgroundDelivery.swift` and
  `PigeonNotificationService.swift` let a host receive while iOS suspends it:
  the host's own relay pushes, its extension drains the mailbox into a spool
  with a Keychain copy of the root seed and never opens the vault, and the
  host applies the spool before `start`
  ([ADR 0017](docs/adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)).
  The embedding guide (`crates/pigeon-client/docs/`, published as "Embed Pigeon")
  states the host contract and the background steps. Its code samples come
  from `crates/pigeon-client/examples/quickstart.rs` and the SDK's
  `QuickstartTests.swift`, `LiveRelayTests.swift`, `LivePersonTests.swift`, and
  `BackgroundDeliveryTests.swift`, so they compile in `scripts/check.sh`.
  Its only manifest is the root `Package.swift`, which `sdks/swift/Package.swift`
  links to, so that apps can add the repository by URL. The `SDK release` workflow
  writes the zip's checksum and the generated bindings into the release commit,
  never into `main` (`docs/RELEASING.md`). The Rust, Swift, and Python SDKs share one
  version and the tags `v<version>`. The `iOS app release` workflow drafts app
  releases, tagged `ios-v<version>`.
  A second library in the package, `PigeonCloudHistory`, keeps sealed history in the
  user's private CloudKit database (`CloudHistoryStore`) under keys in iCloud Keychain
  (`CloudHistoryKeys`). Only an app that adds it needs an iCloud entitlement. In
  the Pigeon app only `Core/CloudHistory/HistoryCloud.swift` may name it, which
  `one-door-to-icloud` in `xfmt.toml` checks.
- `crates/pigeon-mesh/` is a small Rust crate (`MPL-2.0`) that holds the framing of
  every 1:1 relay item: the packet and the recipient-addressed session envelope.
  It carries opaque ciphertext and performs no cryptography, so every client
  shares one wire format by linking it. Its encodings never change, because
  released apps read them. Pigeon has no nearby delivery
  ([ADR 0020](docs/adr/0020-pigeon-delivers-only-over-relays.md)); do not
  reintroduce it.
- `crates/pigeon-relay/` is the Rust (axum/tokio) zero-knowledge relay server; ships as a
  Docker image. See the Remote Delivery section below.
- `crates/pigeon-client/` (`MPL-2.0`) is the headless client library: direct
  messages over relays, interoperable with the app. It links `pigeon-core` and
  `pigeon-mesh` directly (no FFI), offers only `X25519MLKEM768` in relay TLS,
  and seals its identity seed, core checkpoint, and contact directory with
  XChaCha20-Poly1305 under an Argon2id passphrase key, or under a key the host
  supplies while the host's own key store signs. It has no terminal code
  and keeps no message history unless the host asks for it: history belongs to
  the host. With the `history` feature and `Client::use_history`, `src/history/`
  keeps it as sealed entries in SQLite (ADR 0018). The client hands
  the host each event at least once with a stable id (`next_event`), and
  acknowledges it to the core, and sends its delivery receipt, only after the
  host calls `ack(id)`. Every host records an event durably before acking and
  deduplicates by id (ADR 0006).
- `sdks/python/` (`MPL-2.0`) is the Python package (`pigeonwire`, imported as
  `pigeon`): maturin builds a wheel from `pigeon-ffi` with the `history` feature
  and the `sdk` profile, and UniFFI generates `pigeon.ffi`, which is gitignored. The
  hand-written `pigeon/__init__.py` re-exports it and adds `updates` and
  `drain_events`. The Python samples in the embedding guide come from its
  `tests/test_quickstart.py`, `tests/test_live_persons.py`, `tests/test_live_approval.py`,
  `tests/test_live_linking.py`, and
  `tests/directory_server.py`.
- `crates/pigeon-cli/` (`AGPL-3.0-only`) is the terminal client (`pigeon` binary) built
  on `pigeon-client`: argument parsing, the interactive chat, output, and its
  message history, sealed in the same vault under its own label.
- `crates/pigeon-e2e/` (`AGPL-3.0-only`, never published) is the end-to-end harness:
  `pigeon-client` peers against a real `pigeon-relay` behind
  `scripts/live-relay/tls_proxy.py` on uv's managed Python (OpenSSL 3.5 or newer, so
  `X25519MLKEM768`), with a CA made for each run. Its scenarios are
  `#[ignore]`d; `scripts/e2e.sh` runs them.
- `apps/ios/PigeonNotificationService/` is the notification service extension that
  spools relay ciphertext while the phone is locked; `apps/ios/Shared/` holds the
  code compiled into both it and the app (`SharedDelivery`, `SharedMailboxConfig`).
- `apps/ios/PigeonShareExtension/` is the share extension: it saves one shared
  web link or text to `SharedLinkInbox` (`apps/ios/Shared/`) for the app's
  "Send to" sheet, and touches no keys, core state, or network.


### Repository map (where things live)

App `Core/`:
- `Core/Identity/` — the ML-DSA-65 root key (`IdentityManager`), purpose-scoped
  keys (`CoreIdentityProvider`), Keychain persistence (`KeychainStore`), the
  classical-identity upgrade (`IdentityUpgradeFlow`), the device move over
  ML-KEM-768 (`IdentityMove*`), and `SafetyNumber` (from member ids).
- `Core/Session/` — `SessionManager` (`@MainActor @Observable`) is the central
  coordinator: it sends the user's commands to the engine, saves what the engine's
  events change, and shows contacts, groups, and conversations. It is split
  across `SessionManager.swift` and its `SessionManager+*.swift` extensions
  (unlocking, engine events, messaging, contacts, message requests, groups,
  relays, background delivery, reactions, and `+UI.swift` UI passthroughs).
  History records `DirectChatEvent` and `GroupChatEvent` (`ChatEvent.swift`), which
  the app owns, and names a person by member id, or by person id
  once they linked several devices (`SessionManager+Persons.swift` moves the chat). An event is saved before the
  engine gets its `ack`, and an event id seen before changes nothing.
- `Core/History/` — the app's messages in the SDK's history.
  `ChatHistory` reads and writes it, and a note (`RowNote`) holds what only this phone
  knows of a message, such as its delivery. For a message that history holds, the app
  shows what history says and applies no rule of its own. `HistoryMove` moves the
  messages of versions before 2.7.0, once, at an unlock.
- `Core/CloudHistory/` — iCloud history. `CloudHistory` holds the user's choice and
  every state, syncs, and deletes the copy. `HistoryCloud` is the one door to
  `PigeonCloudHistory`, and `HistoryGate` shuts it in the middle of a sync. An unlock opens
  history for this device first, so no iCloud state can hold it up.
  `HistoryFiles` copies the phone's photos and files into history, a few at a time, once
  iCloud history is on.
- `Core/Engine/` — the one place that opens `MessagingClient` (`EngineLauncher`,
  `EngineVault`), maps its events (`EngineEvent`), turns its connections on and
  off (`EngineConnections`), and drains mail in the background
  (`EngineBackground`). `EngineHandover` and `AppState+Import` move the state of
  versions before 2.6.0 onto the SDK, once, at the first unlock. `EarlierState`
  and `EarlierSpool` then delete what that version left. An app that ran
  before the import cannot open the state after it.
- `Core/Groups/` — `GroupInviteLink`, which encodes and decodes invite links.
- `Core/Contacts/` — `Contact` and `ContactCard` (the QR/scan payload, an
  unsigned version 4 card: member id, mailbox address, name, relay URLs).
- `Core/Transport/` — `RelaySettings`, `RelayPinger`, and `RelayStatus` (why a
  relay fails and what the user can do). The SDK owns the connections. Only the
  import reads `DroppedRelays` and `PushRegistrations`, which versions before
  2.6.0 stored.
- `Core/Storage/` — `Vault` and `EncryptedStore` (sealed contacts and settings) and
  `MediaStore` (sealed attachments).
- `Core/Notifications/` — `MessageNotifier` and `RemoteNotificationManager`
  (APNs registration).
- `Core/Diagnostics/` — `DiagnosticEvent`.
- `Core/Linking/` — the user's own devices: `DeviceLinking` (the switch), `LinkFlow`
  (linking one device to another), `DeviceSetup` (what a new device still asks), and
  `OldMessages` (sending old messages to a linked device).
- `Core/Links/` — link detection (`MessageLinks`, `LinkHost`), Pigeon's own
  links (`PigeonLink`), and the sender's bounded preview fetch
  (`LinkPreviewFetcher`, `LinkPreviewMetadata`, `LinkPreviewDraft`).

App `Features/`: `Onboarding/` (`UnlockView`, `OnboardingNameView`, `OldMessagesView`,
`IdentityUpgradeView`), `Home/` (`ChatsListView`, `MenuView`,
`RelaySettingsView`, `AdvancedSettingsView`, `IdentityMoveView`,
`BlockedContactsView`), `Chat/` (`ChatView`), `Contacts/` (`AddContactView` =
scan/paste flow, `IdentityQRView` = show my QR, `MessageRequestsView`,
`QRScanner`, `QRCode`), `Groups/` (create, settings, invite links, joining),
`History/` (`DevicesAndHistoryView`, `RecoveryKeyView`, `RestoreWithKeyView`, `RestoredChatView`),
`Devices/` (the user's devices, linking, old messages), `Components/`.

`crates/pigeon-core/src/`: `identity/` owns root identity, ML-DSA-65 keys
(`identity/signing.rs`), MLS identity, invite inbox HPKE, and the contact card
and safety number (`identity/contact.rs`); `directory/` owns a host directory's
signed device lists and the persons they describe (ADR 0018), and in `directory/linked/` what devices without a directory say of each other (ADR 0023), which a group checks too (ADR 0024); `group/` owns the MLS group engine,
policy, coordinator, and recovery; `pairwise/` opens and joins two-member MLS
groups; `client/` owns commands, events, and transactions,
with the 1:1 chat transactions in `client/transaction/pairwise/` and those that act for a whole person in `client/transaction/persons/` (`lists.rs` follows a device list, `header.rs` reads who a payload is from, `sending.rs` sends to every device, `waiting.rs` holds what waits for a device, `history_notes.rs` notes about old messages between a person's devices, `linking.rs` links and removes devices, `linked.rs` tells and hears of them); `client/transaction/group_upgrade/` replaces a group of devices with one of linked people; `client/transaction/group_devices/` keeps each person's devices in a version 5 group in step with their list (`group/policy/persons.rs` is who is in one, `group/evidence.rs` what a commit carries to prove a change), and `group_devices/moving.rs` takes out admins who lost every device and moves the group to a new mailbox; `storage/` owns checkpoint and OpenMLS state boundaries (`checkpoint.rs` finds the parts of a checkpoint that changed, for a store that keeps chats apart; `mls_state.rs` keeps each chat's MLS state apart in memory); `wire/`
owns bounded protobuf decoding; `error.rs` holds shared errors. The protobuf
schemas are split by domain under `crates/pigeon-core/proto/pigeon/wire/v1/`. Behavioral tests live
under `crates/pigeon-core/tests/`.

`apps/ios/PigeonFFI/Sources/PigeonFFI/`: `PigeonCoreClient.swift` (the core
that versions before 2.6.0 drove),
`PigeonContactCard.swift`, `PigeonAttachment.swift`; `Generated/`
(protobuf bindings — gitignored build output).

`crates/pigeon-client/src/`: `vault/` (sealed files, and the key that seals them), `identity/` (identity keys in
the vault or the host's key store, and the core checkpoint store, one sealed file for each chat), `card.rs` (contact cards and share links),
`client/` (sending, receiving, the acked event stream over `pigeon-core`,
directory-vouched contacts in `trust.rs`, device lists and persons in `persons.rs`, who a send goes to in `recipient.rs`, what other devices say in `person_events.rs`, decisions one device tells the user's others in `decisions.rs`, linking devices that have no directory in `linking/` (the QR code, the notes that agree on a code, and linked devices in groups), the code that two devices show in `device_code.rs`, contact changes that survive a crash between core and directory in
`contact_steps.rs`, the relays attachments may be fetched from in `known_relays.rs`, moving an app's own state in, once, in `import.rs`, what a locked key interrupted in `interrupted.rs`, recording into history in `history.rs` and `observed.rs`, a user's recovery key in `history/recovery.rs`, asking for and approving old messages on a new device in `approval/` (the notes that agree on a code, and the bundles), the groups API in `group.rs`, upgrading a group of devices in `group_upgrade.rs`, keeping people's devices in step with their lists and groups that wait at an unknown directory key in `group_devices.rs`, replies, previews, reactions, and notices in `content.rs`, edits, deletes, read receipts, and typing in `changes.rs`, group texts under a host's own id in
`group_sends.rs`, message ids the host is never told in `quiet.rs`, batched group delivery receipts in `group_receipts.rs`, invite links in `invite.rs`, sending a message again in `resend.rs`, changing a group's relay in `group_move.rs`, push tokens and the relays that still hold an old one in `push.rs`, and the one-way export of a client to another device in `state_export.rs`),
`history/` (sealed message history, behind the `history` feature: facts and their
encoding, keys, sealing, how facts combine in `merge.rs`, the SQLite rows, reading and
search in `view.rs`, chats that are one person's in `people.rs`, the exchange with a store in `sync.rs` and `intake.rs`, what one device gives another in `handover.rs`, what a new device believes of it in `takeover.rs` and `told.rs`, and the backup that a recovery key opens in `recovery/`), `event.rs` (the events a host
receives, with those about people in `event/person.rs`), `change.rs` (the edit and delete check hosts run), `directory.rs` (the sealed contact directory and trust levels),
`route/` (the pure routing table), `tasks.rs` (background tasks that stop
together), `relay/` (the relay hub and typed mailbox
frames, push token registration in `push.rs`, a contact's preferred relay and its fallbacks in `preferred.rs`, the delay and own connection for copies to the user's other devices in `apart.rs`, bundles of old messages in `handover.rs`, typed connection states in `connections.rs`, an anonymous relay check in `probe.rs`, and the vault-free mailbox drain
in `drain.rs`), `spool.rs` (the envelope spool between relay and core: store,
then ack; apply, then remove), `wake.rs` (the wake settings beside the spool),
`group_relay/` (group relay protocol 9 and 10 connections: which to open,
admission work, one session's state, the relay coordinator's key,
receipts, and candidates, and Welcome drop fetches), `invite/` (invite and
reply inboxes over the mailbox protocol: reading and publishing), `tls.rs` (the
post-quantum rustls provider). Behavioral tests live in each module.

`crates/pigeon-cli/src/`: `main.rs` (commands), `chat.rs` (interactive chat),
`display.rs` (terminal output), `history.rs` (message history: records each
event, seals, then acks), `history_changes.rs` (checked edits, deletes for
everyone, and read receipts in history), `connect.rs` (starting the hub, flushing the outbox),
`files.rs` (sending a file, saving an attachment under a safe new name).

`crates/pigeon-e2e/src/`: `config.rs` (the paths a run needs, from the environment), `relay.rs` (a relay process that can restart on its state
directory), `proxy.rs` (the TLS proxy and its OpenSSL check), `ca.rs` (the
run's CA), `peer.rs` (one client with its own vault and runtime), `probe.rs`
(take an envelope without acking it, or find a mailbox empty), `group.rs`
(groups through the client's groups API, and a large group's owner and
members), `person.rs` (people with several devices, and a host's directory), `people.rs` (such people in one group), `cloud.rs` (a person's history store and keys, which outlive their phones), `released.rs` (a peer in `released/`, a workspace of its own that runs the client of Pigeon 2.6.1), `wake.rs` (a loopback stand-in for APNs, and a drain as the
notification service extension runs it). Scenarios live in
`crates/pigeon-e2e/tests/`.

`crates/pigeon-mesh/src/`: `packet.rs` (`MeshPacket`), `envelope.rs`
(`SessionEnvelope`, `EnvelopeType`). Behavioral tests live in each module.

`formal/` holds the ProVerif models of first contact, relay mailbox ownership,
Welcome drops, invite links, group relay capabilities, group registration,
coordinator receipts, and recovery, the identity move, attachments,
message changes and receipts, sealed sender, device lists, groups of persons and of linked people, upgrading a group, sealed history, approving a device for old messages, the backup that a recovery key opens, linked devices, and the code that links one, with `properties.tsv` (expected results) and `mutants.tsv`
(broken variants each property must catch). `formal/README.md` states each
property and what it does not cover.

Tests live in `crates/pigeon-core/tests/`, `crates/pigeon-mesh/src/` and `crates/pigeon-client/src/`
(per-module), `crates/pigeon-ffi/src/` and `crates/pigeon-ffi/tests/` (Rust FFI seam; `tests/sdk.rs` and
`tests/sdk_persons.rs` need `--features sdk`, and `tests/sdk_history.rs` and `tests/sdk_recovery.rs` `--features history`), `apps/ios/PigeonFFI/Tests/` (Swift round-trip),
`sdks/swift/Tests/` (SDK from Swift; its live tests run under
`scripts/e2e.sh --swift`), `sdks/python/tests/` (SDK from Python; its live
test runs under `scripts/e2e.sh --python`),
and the app's `apps/ios/PigeonTests/` target. Docs of note: `docs/SECURITY_MODEL.md`,
`docs/HOW_IT_WORKS.md`, `docs/ROADMAP.md`.

## Security Invariants

- Never log private keys, message keys, root keys, chain keys, plaintext message
  bodies, safety-number seeds, or raw Keychain values.
- Long-term private identity material must stay in the Keychain and must not sync
  through iCloud or backups. A history key, which only opens sealed history, and
  what seals it to the user's recovery key (a public key and a MAC key) are the
  only synchronizable items, and only `CloudHistoryKeys.swift` makes them
  (`only-history-keys-sync` in `xfmt.toml`).
- Prefer CryptoKit or audited platform APIs. Do not implement cryptographic math.
- Every asymmetric primitive Pigeon controls is post-quantum only: ML-KEM-768
  for key establishment, ML-DSA-65 for signatures, and MLS ciphersuite `0x0051`
  for groups and 1:1 chats. A classical asymmetric primitive (X25519,
  Curve25519, Ed25519, P-256) is a defect, not a fallback. The two exceptions
  are APNs provider tokens (ES256, required by Apple) and relay TLS (hybrid
  `X25519MLKEM768`); neither carries message content. See
  [ADR 0002](docs/adr/0002-post-quantum-only-asymmetric-cryptography.md).
  The migration record and its open device checks are in
  [docs/design/post-quantum-migration-plan.md](docs/design/post-quantum-migration-plan.md).
  Classical names that remain in code only refuse or delete pre-migration
  state (an Ed25519 seed, a version 1 to 3 card, a format 1 vault).
- Treat transport metadata as observable by attackers unless explicitly
  protected.
- Authenticate all protocol headers and routing metadata that affect decryption,
  replay handling, trust, or message ordering.
- Use explicit domain separation strings for every KDF context.
- Do not silently reset identity or trust state. User-facing identity changes
  must be deliberate and obvious.
- **Delivery to a locked device is a product requirement.** Messages must keep
  arriving while the screen is locked, and whatever the app does with them must
  still be durable. Receiving while locked is always on, and no setting turns
  it off. The root seed's Keychain item is always
  `AfterFirstUnlockThisDeviceOnly`, so the locked paths can sign the relay's
  mailbox challenge
  ([ADR 0010](docs/adr/0010-receiving-while-locked-is-always-on.md)). MLS
  signing, group-capability, and recovery keys stay `whenUnlocked`. Each case
  below must keep working:
  - *Running, screen locks.* The vault DEK is already in memory, so Pigeon
    decrypts, records, and **persists** normally. Anything on that path — file
    protection classes, Keychain accessibility, background task assumptions —
    must be writable/readable with the device locked. This is why the encrypted
    store uses `completeFileProtectionUntilFirstUserAuthentication` rather than
    `complete`: a `complete` file cannot be written while locked, so saves failed
    silently, losing received messages and leaving the sealed MLS state behind
    the live state (key reuse after relaunch). Confidentiality still comes
    from sealing the blob under the presence-gated DEK, not from the file class.
  - *Cold background relaunch while locked.* The DEK is unreachable, so the app
    cannot decrypt or open the engine: the SDK spools the ciphertext
    (`drainWhileLocked`), fsynced before the relay gets its ack, and the app fires
    one content-free notification. Never widen DEK accessibility to "fix" this.
  - *Push while the app is not running.* The notification service extension
    spools ciphertext (fsynced) and only then acks the relay; the app drains the
    spool after unlock (`receiveSpooled`). The extension must never decrypt,
    touch core or MLS state, or ack anything it has not durably spooled.
- Never let a persistence failure pass silently. A save that does not land means
  the sealed state is behind the live state; for the crypto blob that is stale
  MLS state, which is a correctness *and* security problem.
- For security-affecting code, add or update tests before considering the work
  complete.

## Coding Style

- Follow existing Swift style: small types and explicit names.
- xfmt refuses comments other than doc comments, license headers, and those a
  tool reads. Put a rule in a name, a type, a test, or a check instead. Doc
  comments describe current behavior, not history: no issue/PR numbers (`(#42)`)
  and no "new"/"now"/"recently". Traceability lives in git and the PR.
- Keep app code and reusable crypto/package code separated.
- Preserve Swift 6 concurrency assumptions. Add `Sendable` only when the type
  really is safe to move across isolation boundaries.
- Keep wire encodings deterministic and documented.
- `crates/pigeon-core/src/storage/openmls_codec.rs` is deliberately hand-rolled: it
  stores OpenMLS's JSON values compactly, and no maintained crate does that
  with length independent of the secret bytes. See
  [ADR 0003](docs/adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md).
- The relay's WebSocket upgrade is deliberately hand-rolled
  (`crates/pigeon-relay/src/socket/handshake.rs`) and reads through `LimitedRead`
  (`crates/pigeon-relay/src/socket/inbound.rs`). axum's `WebSocketUpgrade` and
  tokio-tungstenite fix a socket's message limit at upgrade time, but a group
  socket must accept only small frames until it authenticates and then charge
  larger ones to the relay-wide inbound byte budget. The handshake checks
  mirror axum's, and tungstenite still derives the accept key and parses frames.
- The app's link preview fetch and `<head>` meta-tag reader are deliberately
  hand-rolled (`apps/ios/Pigeon/Core/Links/`). LinkPresentation's
  `LPMetadataProvider` cannot turn off cookies or bound the bytes and
  redirects it follows, and the sender's fetch must be anonymous and bounded
  ([ADR 0013](docs/adr/0013-the-sender-builds-link-previews.md)). Only the
  sender ever fetches; never add a fetch on the receive path.
- Avoid broad refactors while changing cryptographic or identity code.
- Use `rg` for search and read nearby code before editing.

## Testing And Verification

`scripts/check.sh` is the check command. Run it before reporting work done:

```sh
scripts/check.sh         # xfmt with every linter and static check, workspace tests, and the Go directory sample
scripts/check.sh --all   # also the XCFramework, both Swift packages' tests, iOS device build, app tests compiled but not run, and the Python package (macOS)
```

`scripts/clean.sh` deletes the build output of every worktree, and
`--dry-run` lists it first. `scripts/check.sh` stops when the disk is low, and
deletes this worktree's `target` when it passes 30 GB. Give every `xcodebuild`
`-derivedDataPath target/xcode`, so its output goes when the worktree does.

`xfmt --check .` is every linter, format check, type check, and static check:
Clippy, cargo-deny, `go vet`, SwiftLint, `ty`, and the repository's own
rules. `xfmt.toml` lists them, and the exceptions with their reasons. Add a
new one there, never beside it. `xfmt --check --only NAME .` runs one. The tools
it needs are in [CONTRIBUTING.md](CONTRIBUTING.md). `xfmt .` formats every
file.
Use `--all` for any change that touches `pigeon-core`, `pigeon-mesh`,
`pigeon-ffi`, `crates/pigeon-core/proto/`, `proto/`, `sdks/python/`, or the app.
While iterating, these narrower commands are optional:

```sh
cargo test --manifest-path crates/pigeon-core/Cargo.toml    # Rust messaging core
cargo test --manifest-path crates/pigeon-mesh/Cargo.toml    # relay item framing (Rust)
cargo test --manifest-path crates/pigeon-ffi/Cargo.toml     # FFI seam
bash crates/pigeon-ffi/build-xcframework.sh                 # regenerate bindings + XCFramework
swift test --package-path apps/ios/PigeonFFI                # Swift round-trip across the FFI
swift test --package-path sdks/swift                        # the SDK from Swift (live tests skipped)
scripts/e2e.sh --swift                                      # the SDK from Swift against a real relay
uv run --directory sdks/python pytest                       # the SDK from Python (builds it; live test skipped)
scripts/e2e.sh --python                                     # the Python wheel against a real relay
scripts/measure-send-time.sh                                 # one send with 50, 100, and 200 device chats
scripts/measure-sdk-size.sh                                 # bytes the SDK, and the core alone, add to a linked iOS app
xcodebuild build -project apps/ios/Pigeon.xcodeproj -scheme Pigeon -derivedDataPath target/xcode -destination 'generic/platform=iOS'
go -C proto/directory/go test ./...                         # the Go directory server sample
cargo test --manifest-path crates/pigeon-relay/Cargo.toml   # relay (Rust)
cargo test --manifest-path crates/pigeon-client/Cargo.toml --features history  # headless client: vault, client, relay hub, sealed history (Rust)
cargo test --manifest-path crates/pigeon-cli/Cargo.toml     # terminal client (Rust)
scripts/verify-protocols.sh                                 # ProVerif models in formal/
```

`scripts/verify-protocols.sh` is separate from `scripts/check.sh` because it
builds ProVerif from source and needs OCaml (`brew install ocaml` or
`sudo apt-get install ocaml`); CI runs it in the `Formal` workflow. Run it,
and follow `.claude/skills/verify-protocols/SKILL.md`, when you change
code that a model in `formal/` describes. The skill's coverage record lists
those files. Never weaken a
property or a model to make it pass.

`scripts/e2e.sh` is the end-to-end suite: it builds the relay and runs the
`pigeon-e2e` scenarios (pairing, 1:1 both ways, requests accepted and declined, blocking, directory-vouched contacts and key changes, devices linked and removed without a directory, also with a contact on a released client, a lost phone that owned a group of linked people cut off, a plain member's new device joining one, a group of devices upgraded once a member on a released client is gone, one upgraded by the owner's tablet after the phone was lost, delivery receipts, edits, deletes, read receipts, and typing in 1:1 chats and groups with a forged group edit refused,
redelivery after a crash, a relay restart with deposits in flight, a contact's relay seeing the connection
close once it stored a message, one connection each to a shared relay, peers on
different relays, a card with two relays while one is down, first contact
across relays, a user moving relays, a move announced in the chat, a message
left on a dropped relay, the classical-only TLS hint, three peers messaging in
a group over the group relay, a group message sent while the relay is down,
two admins committing at once in the relay coordinator's order, a commit made
while the relay is down, a member offline through a capability replacement
catching up, a fourteen-member group whose Welcome drop is larger than a
mailbox entry, its owner restarting while it forms, a stranger joining by
public invite link, a private link with one request approved and one
declined, a revoked link whose request never reaches the admin, a member
who joined by link leaving with no 1:1 chat to an admin, and membership
changes through the groups API reaching every member in the coordinator's
order, a member removed and added again who follows later changes, someone who joins a group whose first changes the relay has deleted, a member warned that they cannot follow a group who is added again, someone who joined by link added again from contacts, a message and a file that reach every device of two people, a device that a signed list adds and removes in the middle of a chat, a device its user rejects, a group that holds every device of two people and a file they all fetch, a group whose devices are added, removed, and rejected, an admin who loses one phone and acts from the other, a group whose only admin replaces their only phone, also through crashes, a relay restart, and members who act at once, a group held at a change by an unknown directory key that goes on once the key is pinned, a group with a peer on the client of Pigeon 2.6.1 and a group of persons that refuses it, a new device that gets old messages once the user approves it, though both restart midway, a ghost and devices that were declined or never answered that get only new ones, a person who lost every device and gets old messages with their recovery key, which stops working once it is replaced, a suspended peer woken by a push whose mailbox drains into a spool and
is recorded once, and a crash after applying a spooled entry).
Its relays ask for little admission work before they register a group, except
in `tests/admission.rs`, which runs one at the relay's default.
It needs cargo and uv, not Xcode. Most scenarios take seconds once built. The ones with several devices of a person take minutes, because their copies are delayed.
`scripts/e2e.sh --swift` (macOS) instead runs the `PigeonClientSDK` Swift
tests against the same relay and proxy, served by `pigeon-e2e`'s `world`
example: three SDK clients chat 1:1, form a group, and one joins it by link,
a stopped client receives through the spool exactly once, and a person with two devices
chats 1:1 and in a group while a device is added and one is dropped. A new device
gets old messages once it is approved, or with the user's recovery key. A group of devices is upgraded.
`scripts/e2e.sh --python` builds the Python wheel (or takes
`$PIGEON_PYTHON_WHEEL`) and runs its tests, the quickstart and the same scenarios of several devices included, against
that relay.
The Rust suite is a
release gate, not a PR check. `.github/workflows/e2e.yml` runs it before the
relay image or the SDK package is published, and on pull requests that change
`pigeon-e2e` or its scripts. Run it after changing `pigeon-client`, the relay's
mailbox, or relay TLS.

`scripts/live-relay-test.sh` runs `PigeonTests/LiveRelayTests`: app sessions with
their real engines against a local `pigeon-relay` behind TLS, on a
throwaway simulator that trusts a throwaway CA. It is opt-in (the test skips
unless `PIGEON_LIVE_RELAY_URL` is set) and needs `uv`. Run it after changing
how the app talks to relays.

`EngineUpgradeTests` updates from the state released apps left on disk
(`apps/ios/PigeonTests/Fixtures/`). `scripts/write-released-state.sh` rebuilds a
fixture from a git ref: it builds that release and runs a chat between made-up
people on it.

`scripts/system-trust-test.sh` (macOS) shows that the SDK uses a relay whose root
certificate the user installed, on a throwaway simulator that trusts a throwaway
CA. Run it after changing `pigeon-client/src/tls.rs` or `src/tls/`.

Useful discovery command:

```sh
xcodebuild -list -project apps/ios/Pigeon.xcodeproj
```

If a command fails because a sandbox blocks SwiftPM or Clang cache writes under
the user home directory, report that clearly and rerun only with explicit user
approval.

## Agent Workflow

1. Read `README.md`, this file, and any relevant files under `docs/`.
2. Inspect the code paths involved before planning a change.
3. For crypto, identity, trust, or transport behavior, identify the attacker
   model and state which invariant is being preserved.
4. Make small, reviewable edits.
5. Run tests/builds that match the risk of the change.
6. In the final response, summarize what changed, what was verified, and any
   remaining security caveat.

## Remote Delivery (decided)

Every message goes over **federated, zero-knowledge relays**. The official relay
is enabled on a fresh install, as are content-free push wake-ups. Users can
disable either in settings, and with every relay off they receive nothing. A
relay is a blind ciphertext mailbox: clients address delivery to a recipient's
advertised relay(s); the relay never sees plaintext and is never
trusted for confidentiality, authentication, or integrity. The relay server
lives in this repo (`crates/pigeon-relay/`), ships as a Docker image, and is federated from the
start (many independent relays, chosen per user — no server-to-server protocol).
See [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md) §6.1.

## Do Not Do

- Do not add analytics, telemetry, or cloud sync, except history sealed by the SDK
  (ADR 0018), and do not add *new* network
  services beyond the decided relay (above), without an explicit product decision.
- The relay must stay zero-knowledge: never give it plaintext, keys, linkable
  logs, or any field that lets it read, link, or forge content.
- Do not introduce unaudited crypto dependencies casually. The one recorded
  exception is RustCrypto `ml-dsa` for ML-DSA-65 verification (ADR 0002).
- Do not enable draft, debug, or test-only OpenMLS features, except
  `draft-ietf-mls-pq-ciphersuites` (ADR 0002). Keep the OpenMLS crate family
  pinned exactly.
- Do not add a classical asymmetric primitive or crate (`ed25519-dalek`,
  `x25519-dalek`, `curve25519-dalek`, `vodozemac`, `p256`, `ring`, CryptoKit
  `Curve25519` or `P256`). `deny.toml` bans the crates as direct dependencies
  of workspace crates, and `no-classical-crypto` in `xfmt.toml` refuses the
  CryptoKit types; `xfmt --check .` runs both.
- Do not weaken Keychain accessibility for convenience.
- Do not break locked-device delivery (see Security Invariants). Tightening a
  file-protection class or Keychain accessibility that sits on the receive path
  is a regression, not hardening, unless the locked path still works end to end.
- Do not paper over authentication failures with retries or fallback plaintext.
- Do not store secrets in `UserDefaults`, files, logs, previews, screenshots, or
  test fixtures.
- Do not claim the app is production-secure or audited.
