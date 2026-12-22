# Embedding SDK plan

Goal: any app or service uses Pigeon as its messaging backend by adding one
package. That means a Swift package, a Python wheel, an npm package, and the
Rust crates. Tracks issue #263.

## Done means

- An iOS app adds the root `Package.swift` by URL and tag `vX.Y.Z`. It runs
  the Swift quickstart against a live relay, and it receives messages while
  suspended.
- `pip install` of the wheel runs the Python quickstart against a live relay.
- `npm install` of the package runs the web quickstart in a headless browser
  against a live relay.
- One tag `vX.Y.Z` publishes all of them, and CI runs every quickstart first.

## Findings that shape the plan

- **Size (#256).** Fixed in #316: the zip went from 119 MB to 39 MB. The `sdk`
  profile's `lto = "fat"` never ran, but it left LLVM bitcode in every
  dependency.
- **Relay retention.** Relay blobs and mailbox entries expire after 30 days by
  default, so the relay can carry a history sync but cannot be the store for a
  backup. A recovery-key backup needs durable storage that the host supplies.
- **One leaf per member.** A member id names one device: its root key, relay
  mailbox, and MLS leaf. The core allows one leaf per member id, and a 1:1 chat
  is two members that never commit (ADR 0004, ADR 0016). The multi-device
  design keeps all of that and groups devices into persons above it.
- **State per chat.** Each 1:1 chat adds about 34 KB to the client checkpoint,
  and every command rewrites all of it. With 200 chats a send takes 234 ms on
  an M5 Pro. Fan-out multiplies the chats, so D3 fixes this first.
- **Vouching after first contact fails.** If a contact's KeyPackage arrives
  before the host vouches for them, every send to them fails. D2 starts with
  the fix.
- **WebAssembly.** `pigeon-core`, `pigeon-mesh`, and `pigeon-client` without
  `runtime` compile for `wasm32-unknown-unknown` once OpenMLS `js` and
  getrandom `wasm_js` are on. They compile but have not been run. The
  `runtime` feature (tokio, tokio-tungstenite, rustls on aws-lc) does not
  build there. tokio appears in 10 of the client's files.
- **Python.** UniFFI's Python generator, run on the `sdk` build of
  `pigeon-ffi`, gives a module that imports and calls
  `messaging_identity_exists` with no new binding code. Python uses UniFFI,
  not PyO3, so the bindings exist once.

## Decisions

- **Web relay TLS.** The web SDK uses the browser's TLS. Relay TLS front ends
  offer only `X25519MLKEM768`, so a browser without it fails to connect. The
  web client cannot check the negotiated group itself and relies on the
  relay's configuration. An ADR records this narrow exception to ADR 0002.
- **Web storage.** IndexedDB, sealed with the native vault format (Argon2id
  and XChaCha20-Poly1305), so the sealing code exists once.
- **Layout.** The repository moves to the `crates/`, `apps/ios/`, `sdks/`
  layout from #263. The move lands after S1 to S4 so the parallel units do
  not rebase across it.
- **No Bluetooth mesh.** The product drops BLE delivery. The envelope and
  packet framing in `pigeon-mesh` stay, because relay items use them.
- **The app runs on the SDK.** The Pigeon iOS app replaces its Swift delivery
  code with `PigeonClientSDK`, so delivery exists once. Existing users keep
  their identity, contacts, and history.
- **Keys.** A host may hold the vault key and the identity keys, and an app that
  ran the core itself imports its state once (ADR 0022). [The app on the
  SDK](app-on-sdk.md) lists what A1 still has to add and how it splits.
- **General features.** Multi-device and history are SDK features for any host.
  Nothing in the API names or favors one app. Inner Swings is an example
  consumer. It runs on iPhone, iPad, and Mac, and its users connect through its
  own accounts (ADR 0008), never by QR. The Pigeon app is another, and has no
  directory. No unit here changes a consumer's repository.
- **Multi-device.** Each device keeps its own identity, and a person is a set of
  devices. A host's directory signs the list of an account's devices. Clients
  add and remove them in existing chats, and every chat shows a notice. The user
  runs no device-to-device step. See [the design](multi-device.md) and ADR 0018.
- **Old messages on a new device.** The directory's word is never enough. The
  SDK offers three routes, and the host picks. The first to land is history in
  the user's iCloud, sealed by the SDK before CloudKit gets it, under a key in
  iCloud Keychain. The second is one tap of approval on a device the user
  already has. The third is a recovery key. With none of them, a new device gets
  new messages only. See [the history design](multi-device-history.md).
- **What syncs.** Only the history key may sync. Identity, MLS, and device keys
  never do.
- **Versions.** One version line. Tag `vX.Y.Z` covers the app and every SDK.

## Units, in landing order

Each unit is one PR against `main`, verified before the next one that
depends on it.

| Id | PR | Depends on | Touches |
| --- | --- | --- | --- |
| S1 | `fix(sdk): shrink the XCFramework zip` (#256) | none | `pigeon-ffi/Cargo.toml`, bindgen binary, `build-xcframework.sh`, `scripts/package-sdk.sh` |
| S2 | `feat(sdk): deliver to suspended iOS host apps` | none | `pigeon-ffi/src/sdk/`, `pigeon-client` delivery, `Pigeon/PigeonClientSDK`, `pigeon-client/docs/swift.md` |
| S3 | `feat(sdk): Python package over the UniFFI bridge` | none | new `sdks/python/`, `scripts/e2e.sh`, CI |
| S4 | `build(core): make the SDK crates publishable` | none | `proto/` location, `pigeon-core/build.rs`, crate manifests |
| M1 | `feat!: drop Bluetooth mesh delivery` | S2 | `Core/Mesh/`, `CompositeTransport`, BLE parts of `pigeon-mesh`, `pigeon-ffi/src/mesh.rs`, docs |
| R1 | `docs(adr): repository layout for the SDKs` and pure moves | S1, S2, S3, S4, M1 | every path; no content edits |
| R2 | `build: point CI, scripts, Xcode, and docs at the new layout` | R1 | workflows, scripts, `.xcodeproj`, docs, AGENTS.md |
| D1 | `docs(adr): several devices per person` | none | ADR, design doc, throwaway prototype |
| D2 | `feat(core): signed device lists and persons`, after the vouching fix | D1, R2 | `pigeon-core`, `pigeon-client`, `formal/`, `proto/` |
| D3 | `feat(client): send 1:1 messages to every device` | D2 | `pigeon-client`, checkpoint storage |
| D4 | `feat(client): sealed history entries` | D2 | `pigeon-client`, `formal/` |
| D5 | `feat(sdk): sealed iCloud history` | D4 | Swift SDK, `scripts/check.sh` |
| D6 | `feat(core): groups of persons` | D2 | `pigeon-core` group policy, `formal/` |
| D7 | `feat(client): keep group devices in step` | D3, D6 | `pigeon-client` |
| D8 | `feat(sdk): device lists in Swift and Python` | D3, D7 | SDK bindings, directory guide |
| D9 | `feat(sdk): approve a device for old messages` | D3, D4 | `pigeon-client`, SDK bindings, `formal/` |
| D10 | `feat(sdk): recovery-key backup` | D4 | `pigeon-client`, SDK bindings |
| D11 | `feat(sdk): link devices without a directory` | D8, D9 | `pigeon-client`, SDK bindings |
| S5 | `feat(sdk): one version line and a root Package.swift` | S1, R2, D5, D8 | root `Package.swift`, `docs/RELEASING.md`, release-version check, `sdk.yml` |
| H1 | `feat(sdk): host-held keys and locked-device delivery` | S2, R2 | SDK vault key source (Keychain, presence-gated key), locked paths |
| A1 | `refactor(app): run the app on PigeonClientSDK` (several PRs) | M1, H1, S5 | `Core/Session/`, `Core/Transport/`, state migration |
| S6 | `refactor(client): runtime-agnostic client core` | A1 | `pigeon-client` transport and storage seams |
| S7 | `feat(sdk): web package over WebAssembly` | S6 | new `sdks/web/`, browser transport and storage |
| S8 | `ci(release): one tag publishes every SDK` | S3, S4, S5, S7 | release workflow; registry credentials |

S1 to S4 run in parallel, each in its own worktree. R1 and R2 then run
alone, because they touch every path.

## Checks per unit

- **S1.** Zip size before and after, with the cause confirmed by section
  sizes. `scripts/measure-sdk-size.sh` does not grow. `scripts/e2e.sh --swift`
  passes.
- **S2.** A test shows a suspended client receiving a message and
  acknowledging it after it resumes, with nothing lost and nothing doubled.
  The locked-device invariants in `AGENTS.md` still hold.
- **S3.** The wheel builds for macOS arm64 and Linux x86_64 and arm64. The
  Python quickstart runs against the `pigeon-e2e` relay.
- **S4.** `cargo package` succeeds for `pigeon-mesh`, `pigeon-core`, and
  `pigeon-client`. The app's bindings are unchanged.
- **R1, R2.** `scripts/check.sh --all`, `scripts/e2e.sh`, and the iOS
  device build pass. `git log --follow` keeps history across the move.
- **D1.** The design answers every open question in its brief, and a prototype
  shows a third device joining a live 1:1 chat.
- **D2, D3, D6 to D8.** End-to-end: a person's second device joins existing
  chats and groups and receives what either side sends. A removed device gets
  nothing sent after each peer applies the new list. A send with 200 device
  chats takes under 50 ms on an M5 Pro. The ProVerif models cover the changes,
  and a released app still chats.
- **D4, D5.** A second device on the same Apple Account shows old messages. A
  test finds no plaintext in the store. Runs on two real devices and a Mac.
  With iCloud Keychain off, the device gets new messages only.
- **D9, D10.** Old messages arrive after one tap or with the recovery key. A
  device added by a hostile directory gets none.
- **D11.** Two Pigeon devices link by QR and share one person.
- **H1.** Tests cover a lock while running, a locked cold launch, a key lost part
  way, a reset, and a passcode set later. State the released app wrote is imported
  and keeps chatting with a contact, and the old core cannot run after it.
- **S5.** A scratch app resolves the package by URL from a local tag and
  builds.
- **S6.** The workspace suite and `scripts/e2e.sh` pass unchanged on native.
- **S7.** The quickstart passes in headless Chromium, Firefox, and WebKit.
- **S8.** A dry run on a test tag produces every artifact. The first real
  publish waits for the maintainer.

## Not doing

- **Kotlin or Android.** Not requested. UniFFI can add it later.
- **The security audit.** It needs an outside firm.
