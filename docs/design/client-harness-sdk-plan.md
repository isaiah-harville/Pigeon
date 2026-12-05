# pigeon-client, end-to-end harness, and SDK plan

Goal, in the operator's order:

1. An end-to-end test of the whole system that needs no iOS simulator: real
   relays, real post-quantum TLS, several clients, scripted scenarios, on Linux
   CI and with one command locally.
2. Then an embeddable package, so other apps and services (Inner Swings first)
   can use Pigeon as their messaging backend.

Both goals need the same thing, the logic between `pigeon-core` and a person,
running headless.
[ADR 0006](../adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)
(Accepted) records the decision and its trade-offs.

Status: shipped in app 2.0.0, with `pigeon-client` 0.1.1 and
`PigeonClientSDK` 0.1.0. C-1 to C-16 have landed. The SDK package is built
but not published. The boxes still open below are follow-ups: C-4's latency
gate, C-3's Caddy check, and C-7's Swift corpus run in CI. The rest of this
plan is the record of how each PR landed.

## What changes

| Area | Before | After |
| --- | --- | --- |
| Delivery logic | Twice: `pigeon-cli` (Rust, 1:1 only) and the app (Swift, everything) | `pigeon-client` (Rust, everything). The CLI and the harness use it. The app adopts it in pieces |
| Outbound routing | CLI routes 1 of 15 outbound kinds. The app routes all 15 across `PigeonCoreWire.swift` and its transports | One pure `route()` in `pigeon-client` for every kind |
| History | CLI engine stores it. App `ConversationStore` stores it | The host stores it. The client hands over events at least once and acks the core only after the host acks |
| Relay TLS roots | CLI: compiled-in WebPKI roots only | WebPKI plus explicitly configured extra roots. Key exchange still `X25519MLKEM768` only |
| End-to-end test | `scripts/live-relay-test.sh`, macOS + simulator, 3 app tests | `pigeon-e2e` crate + `scripts/e2e.sh`: N clients, real relay(s), real TLS proxy, Linux CI |
| App to relay coverage | Swift unit tests with their own frame literals | A golden frame corpus that the relay, the Rust client, and the Swift app all test against. The simulator live test stays as an opt-in local check |
| Embedding | None | Rust crate API. Swift via UniFFI in `pigeon-ffi`. Kotlin later |
| Trust | QR (mutual, in person) or link (request) | Plus directory-vouched contacts with a trust level the host must show, safety numbers always available |

Unchanged: `pigeon-core`, the wire protobufs, the relay protocols (mailbox 5,
group 9), the relay itself, and the app's BLE, notification extension,
Keychain, and locked-device paths.

## Prototype evidence

Run on 2026-12-04, Apple M5 Pro, macOS, debug build, loopback. Throwaway code
lives outside the repository.

1. **The CLI engine extracts cleanly.** Copying `card.rs`, `engine/`,
   `identity.rs`, `relay/`, `tls.rs`, and `vault.rs` (2,745 lines) into a new
   library crate compiled with one change: a test root CA in `relay::connect`.
   No module imports `chat`, `display`, `connect`, or `main`.
   `cargo test -p pigeon-cli --locked` on trunk: 24 passed.
2. **Hybrid-only rustls works against the Python proxy.** Two extracted engines,
   each with its own vault, added each other's cards, so their KeyPackages
   crossed. Each started a relay hub against `pigeon-relay` (built from trunk)
   behind `scripts/live-relay/tls_proxy.py` under `uv run` (OpenSSL 3.5.6), with
   rustls offering only `X25519MLKEM768`. Alice to Bob and Bob to Alice both
   arrived, and Alice saw Bob's delivery receipt. Seven runs:
   - first message, including KeyPackage and Welcome: median 369 ms
     (336 to 394 ms)
   - reply: median 196 ms (177 to 221 ms)

   These latencies are not explained yet. Inferred: debug-build ML-DSA signing
   plus the hub's receipt round trip. C-4 has to explain them before they
   become a gate. They also answer the open PQ-3 perf box ("time to first
   message over a relay with the recipient online"), for debug builds on
   loopback only.
3. **A classical-only endpoint is refused, but with the wrong message.** The
   client refuses a proxy limited to P-256 (Python `set_ecdh_curve`) and a
   LibreSSL `s_server -groups X25519`. Both end the handshake with EOF, not an
   alert. `tls::no_post_quantum_group` matches only `HandshakeFailure` and
   `InsufficientSecurity` alerts. So the user sees `tls handshake eof`
   instead of `relay ... does not offer post-quantum TLS`. C-3 fixes it.
4. **Baseline for groups.** `group_batched_creation`
   (`--release -- --ignored`): a full 128-member group forms in process in
   73.0 s (contacts and `CreateGroup` 23.0 s), 7.69 MB owner outbound, one
   coordinator commit. All 10 tests pass on trunk.

Settled in C-4: uv's managed Linux Python bundles OpenSSL 3.5 (3.5.10 in
Python 3.15.2 on Ubuntu 24.04). Ubuntu 24.04's system Python links OpenSSL 3.0,
which has no ML-KEM, and plain `uv run` prefers it when it is installed, so the
harness asks for `--managed-python` and fails below 3.5.

## Design

Two shapes, sketched against the code:

- **A. The client owns everything, history included.** This is the CLI's
  `Engine`, generalized. Hosts read history from the client. Notices are fire
  and forget. The app already owns history in `ConversationStore`, so history
  would have two owners. A host that crashes after the client acked the core
  loses the message.
- **B. The client owns delivery. The host owns history.** Events reach the host
  at least once with the core's event id, and the client acks the core only
  after the host acks. This is the core's own contract
  (`AcknowledgeEffects`), extended one layer up.

B is the pick. Each piece of state has one owner:

| State | Owner | Where it lives |
| --- | --- | --- |
| MLS groups, 1:1 chats, outbox, pending events, relationships, blocks | `pigeon-core` | Sealed checkpoint |
| Display name, relay hints, trust level per member id | `pigeon-client` | `SealedStore` label `directory` |
| Connections, in-flight deposits, backoff | `pigeon-client` runtime | Memory only. re-derived from the snapshot |
| Conversation history, read state, UI | Host | Host's store (CLI: its vault. App: `ConversationStore`) |
| Identity seed | Host, through core's `SecureIdentity` | CLI: vault. App: Keychain |

API sketch in Rust. Names settle in the review-gated PRs.

```rust
let client = Client::open(Config { store, identity, relays, tls: TlsRoots::WebPki, clock }).await?;
client.card() -> ContactCard;                          // bytes + share link
client.add_contact(card, Introduction::InPerson | Link | Directory(attestation)) -> Contact;
client.safety_number(member) -> SafetyNumber;          // always available
client.mark_verified(member);                          // the only way to reach VerifiedInPerson
client.accept_request(member); client.block(member); client.unblock(member);
client.create_group(name, members, relay) -> GroupId;  // batched adds, Welcome drop
client.create_invite(group) -> InviteLink; client.join(invite_link);
client.send(conversation, text) -> MessageId;
let event = client.next_event().await;                 // at least once
client.ack(event.id);                                  // after the host stored it
```

`route(&OutboundItem) -> Result<RelayAction, RouteError>` and
`disposition(&core::Error) -> Disposition` are pure functions in
`pigeon_client::route`. The runtime calls them, and the app can call them
through FFI.

**Trust levels.** `Unverified` (link, or an incoming request),
`DirectoryVouched { directory, account }` (a host's key directory mapped an
account to this member id), `VerifiedInPerson` (a mutual QR swap, or a safety
number compared and marked). A level never rises by itself. A directory that
maps an account to a different member id produces `Event::DirectoryKeyChanged`
and a new, separate contact. It never replaces the old one. That follows the
`AGENTS.md` rule against silent identity or trust resets. A vouched contact is
weaker than a QR swap: it trusts the host's server. The API returns the level on
every contact so the host can show it.

**What stays Swift.** CoreBluetooth and the mesh driver, the notification
service extension (it must never touch core state), Keychain and file
protection classes, `LockedInbox` and the locked-device rules, background
`URLSession`, and all UI. C-16 moves only routing. Moving the relay transport is
a later decision. It needs evidence that a tokio runtime behind UniFFI behaves
under iOS background suspension.

**Licensing (decided and landed: MPL-2.0 for the SDK path. See Operator
decisions and [ADR 0007](../adr/0007-the-sdk-path-is-mpl-2-0.md)).** Before the
relicense, `pigeon-core`, `pigeon-mesh`, and `pigeon-relay` were `AGPL-3.0-only`. `pigeon-client` links
`pigeon-core`. A closed app such as Inner Swings that embeds the SDK and offers
it to users over a network takes on AGPL obligations for the combined work,
whatever license `pigeon-client` itself has. The options:

1. Keep AGPL. Closed apps cannot embed it.
2. Relicense `pigeon-core`, `pigeon-mesh`, and `pigeon-client` under a weaker
   license, such as MPL-2.0 (file-level copyleft) or Apache-2.0. This needs
   consent from every copyright holder ("Pigeon contributors").
3. Dual-license: AGPL, plus a commercial license from the maintainers.

Development under `AGPL-3.0-only` does not wait on this decision. C-15
(distribution) does.

## Landing model

Each PR branches from `main` and merges on its own once green. No integration
branch is needed, because no PR changes a wire format or the core. The CLI
moves first as a pure move, so every later PR builds on a crate that is already
in use.

## PRs in landing order

```
C-0 ─▶ C-1 ─▶ C-2 ─▶ C-4 ─┬─▶ C-3
                          ├─▶ C-12
                          ├─▶ C-5 ─┬─▶ C-11 ───────────────┐
                          │        ├─▶ C-14 ───────────────┤
                          │        └─┐                     ├─▶ C-13 ─▶ C-15
                          └─▶ C-6 ───┴─▶ C-8a ─┬─▶ C-8b ─┐ │
                                               └─▶ C-8c ─┴─▶ C-9 ─▶ C-10
C-7 (independent, from main) ──────────────────────────────────▶ C-16 (with C-6)
```

| PR | Change | Depends on | Touches |
| --- | --- | --- | --- |
| C-0 | Plan and ADR 0006 | none | `docs/design/`, `docs/adr/` |
| C-1 | Extract `pigeon-client` from `pigeon-cli` (pure move) | C-0 | `pigeon-client/**` (new), `pigeon-cli/src/**`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/rust.yml`, `AGENTS.md`, `LICENSING.md` |
| C-2 | Extra relay root certificates. CLI `--relay-ca` | C-1 | `pigeon-client/src/{tls,relay}`, `pigeon-cli/src/main.rs`, `docs/terminal-client.md`, `docs/host-a-relay.md` |
| C-3 | Name missing PQ TLS when the handshake ends in EOF | C-4 | `pigeon-client/src/tls.rs`, `pigeon-e2e/tests/tls.rs` |
| C-4 | `pigeon-e2e` harness, 1:1 scenarios, release-gate CI job | C-2 | `pigeon-e2e/**` (new), `scripts/e2e.sh`, `.github/workflows/e2e.yml`, `Cargo.toml`, `Cargo.lock`, `AGENTS.md`, `CONTRIBUTING.md` |
| C-5 | Acked event stream. History moves to the CLI | C-4 | `pigeon-client/src/{client,event,directory}`, `pigeon-cli/src/{history.rs,chat.rs,main.rs}`, `pigeon-e2e/tests/` |
| C-6 | Pure routing table for every outbound kind | C-4 | `pigeon-client/src/route/**`, `pigeon-client/src/client/send.rs` |
| C-7 | Golden relay frame corpus, checked by relay, Rust client, Swift | C-0 | `proto/relay/**` (new), `pigeon-relay/src/{mailbox,group}/tests/`, `pigeon-cli/src/relay/wire.rs` or `pigeon-client/src/relay/wire.rs`, `Pigeon/PigeonTests/*RelayProtocolTests.swift`, `Pigeon/PigeonTests/GroupWelcomeDropProtocolTests.swift` |
| C-8a | Group relay connection: hello, admission, register, auth, append, fetch, advance, wake | C-5, C-6 | `pigeon-client/src/group_relay/**` |
| C-8b | Coordinator: key, submit, fetch, receipts | C-8a | `pigeon-client/src/group_relay/coordinator.rs` |
| C-8c | Welcome drops: deposit and fetch | C-8a | `pigeon-client/src/group_relay/welcome.rs` |
| C-9 | Groups API | C-8b, C-8c | `pigeon-client/src/client/group.rs`, `pigeon-e2e/tests/groups.rs` |
| C-10 | Invite links | C-9 | `pigeon-client/src/{invite,relay}`, `pigeon-e2e/tests/invites.rs` |
| C-11 | Message requests and blocking API | C-5 | `pigeon-client/src/client/contacts.rs`, `pigeon-e2e/tests/requests.rs` |
| C-12 | Relay restart, multiple relays, and relay change scenarios | C-4 | `pigeon-e2e/tests/relays.rs` |
| C-13 | UniFFI bindings and the Swift SDK package | C-9, C-10, C-11, C-14 | `pigeon-ffi/src/sdk/**`, `pigeon-ffi/build-xcframework.sh`, `Pigeon/PigeonClientSDK/**` (new), `scripts/e2e.sh` |
| C-14 | Directory-vouched contacts and trust levels (ADR 0008) | C-5 | `pigeon-client/src/directory.rs`, `docs/adr/0008-*`, `pigeon-e2e/tests/trust.rs` |
| C-15 | Embedding guide, versioning, packaging | C-13, licensing decision | `docs/pigeon-client/**`, `zensical.toml`, `docs/RELEASING.md`, `LICENSING.md` |
| C-16 | The app routes through `pigeon_client::route` | C-6, C-7 | `pigeon-ffi/src/route.rs`, `Pigeon/PigeonFFI/Sources/PigeonFFI/PigeonCoreWire.swift`, `Pigeon/Pigeon/Core/Transport/*` |

Independent of each other once their parents land: C-3, C-5, C-6, and C-12
after C-4. C-11 and C-14 after C-5. C-8b and C-8c after C-8a. C-7 branches from
`main` and blocks nothing until C-16.

**Review-gated** (they change an interaction or a public API, so the operator
reviews before merge): C-2 (a CLI flag that widens TLS trust), C-5 (the event
contract), C-9, C-10, C-11 (the public API), C-13 (the Swift API), C-14 (trust
semantics shown to users), C-15 (published packaging).

**Size.** 17 PRs. About 7,000 to 8,000 new Rust lines with tests, 2,745 moved,
and about 1,200 lines of Swift (bindings, tests, and C-16), with C-16 deleting
about 600. The group relay port (C-8a to C-8c, about 1,600 lines) carries most
of the risk: the Swift `GroupRelayTransport.reconcile` holds subtle rules, such
as a replacement registration on a new coordination id. Inferred effort: three
to five weeks of agent work plus review, with C-8 the long pole.

## C-0. Plan and decision

- [x] Depends on: nothing
- [x] Edits: this plan, `docs/adr/0006-*.md` (Proposed), `docs/adr/README.md`
- [x] Builds: the decision on crate boundaries and state ownership, the PR graph, and the open operator decisions
- [x] Result: the operator can accept, change, or reject ADR 0006 before any code moves
- [x] Unit: n/a (docs)
- [x] Live: the prototype in [Prototype evidence](#prototype-evidence) ran. Its numbers are quoted from that run
- [x] Perf: n/a

## C-1. Extract `pigeon-client` from `pigeon-cli`

- [x] Depends on: C-0 accepted
- [x] Edits: `git mv` of `card.rs`, `engine/`, `identity.rs`, `relay/`, `tls.rs`, `vault.rs` into `pigeon-client/src/`. `pigeon-cli` depends on it. Workspace member. `rust.yml` job. `AGENTS.md` architecture and repository map. `LICENSING.md` lists the crate as `AGPL-3.0-only` until the licensing decision. Also needed: the relay image's `Dockerfile` mounts the new crate's manifest so `--locked` resolves the workspace, which the version check makes a relay bump (0.5.4). `.pre-commit-config.yaml` covers the crate.
- [x] Builds: a library crate with the CLI's behavior and no terminal code. No logic changes. `git diff -M` shows all 11 moved files as 100% renames, plus import lines in `pigeon-cli`.
- [x] Result: `pigeon` behaves exactly as before
- [x] Unit: the 24 moved tests pass in `pigeon-client` (same 24 names as on trunk). `pigeon-cli` had no terminal tests and has none. `scripts/check.sh` green
- [x] Live: two homes, one local `pigeon-relay` over `ws://` loopback (no TLS flag exists until C-2): `init`, `card`, `relays`, `add`, `contacts`, `send` as a request, both `listen`, `accept`, reply, `history`, `safety --verified`, and three error paths. The trunk binary and this branch's binary print identical transcripts after replacing cards, member ids, safety numbers, paths, and the port. Bob's `listen` prints the message. Ada's `history` shows `✓✓`.
- [x] Perf: the prototype probe (its patched `connect`, over `tls_proxy.py` with OpenSSL 3.5.6), compiled from this branch's moved sources and run against this branch's relay, n = 7, debug, loopback, Apple M5 Pro: first message median 372 ms (363 to 399), reply median 199 ms (183 to 230). Both within 554 ms and 294 ms.

## C-2. Extra relay root certificates

- [x] Depends on: C-1
- [x] Edits: `TlsRoots { WebPki, WebPkiPlus(Vec<CertificateDer>) }` in `pigeon-client/src/tls.rs`. `tls::client_config` builds the rustls config from `tls::provider()` and those roots, and `relay::connect` uses it through `Hub`. CLI `--relay-ca <pem>` (env `PIGEON_RELAY_CA_FILE`). Docs for self-hosters with a private CA. Also needed: `send` exited 0 when its message stayed queued, so the Live box could not pass. It now exits non-zero (its own commit). `tls::install()` is gone: every connection names its provider.
- [x] Builds: a client can trust a private CA. The key exchange stays `X25519MLKEM768` only, whatever the roots.
- [x] Result: `pigeon --relay-ca ca.pem send ...` works against a relay behind a private CA. Without the flag, the same relay is refused with a certificate error.
- [x] Unit: the provider offers only `X25519MLKEM768` with the default roots and with extra roots. Extra roots are added to WebPKI (store size + 1), not in its place. A malformed PEM gives an error naming the file and the fix. An empty file and a file with only a non-certificate block are refused. A missing file names its path. `scripts/check.sh` green
- [x] Live: two CLI homes, `pigeon-relay` behind `tls_proxy.py` (OpenSSL 3.5.6) with a throwaway CA generated into a temp dir. With `--relay-ca`, Ada and Bob paired by card and exchanged a message each way in interactive chat (1 s each). Without the flag: `invalid peer certificate: UnknownIssuer` on every attempt, then `still queued after 30s`, exit 1. A file with no certificate: exit 1 through both the flag and `PIGEON_RELAY_CA_FILE`.
- [ ] Perf: n/a (one-time config). Not rerun: the C-1 probe was throwaway code outside the repository, and the live check above times whole seconds only. C-4's harness measures it.

## C-3. Name missing post-quantum TLS on a handshake EOF

- [ ] Depends on: C-4. Landed before it: the change is one matcher in `tls.rs` and needs no harness to prove. The harness scenario below moves to C-4.
- [x] Edits: `tls::no_post_quantum_group` also matches an EOF during the handshake, phrased as likely (`relay X closed the TLS handshake; it probably does not offer post-quantum TLS (X25519MLKEM768)`). It matches only tokio-rustls's `tls handshake eof`, so an end of stream after the handshake keeps its own error. Troubleshooting entry and changelog line.
- [x] Builds: the right hint for the failure observed in the prototype
- [x] Result: a user pointed at a classical-only proxy sees the post-quantum hint, not `tls handshake eof`
- [x] Unit: an EOF during the handshake maps to the hint. An end of stream after it, connection refused, and an expired certificate do not
- [ ] Live: by hand, not yet a harness scenario. `pigeon listen` against `tls_proxy.py` (OpenSSL 3.5.6) pinned to P-256, then to X25519: before, `IO error: tls handshake eof` for both. After, the hint for both. Not run: Caddy 2.10 with `curves x25519` (no local image), so whether Caddy sends an alert or an EOF is still unrecorded. C-4 adds `classical_only_proxy_is_refused_with_a_post_quantum_hint`.
- [x] Perf: n/a

## C-4. The `pigeon-e2e` harness

- [x] Depends on: C-2
- [x] Edits: a new test-only crate `pigeon-e2e` (`publish = false`). Its `Relay` fixture spawns `target/debug/pigeon-relay` with a state dir and can stop and restart it on the same dir. Its `TlsProxy` runs `uv run --no-project python scripts/live-relay/tls_proxy.py`. `rcgen` (dev-dependency) makes a throwaway CA. A `Peer` fixture wraps `pigeon-client` with its own temp vault. `scripts/e2e.sh` builds the relay and runs `cargo test -p pigeon-e2e -- --ignored --test-threads 1`. `.github/workflows/e2e.yml` runs it on `ubuntu-latest` with `astral-sh/setup-uv`. As built, with these differences: the fixtures live in the crate's library, so `rcgen` is a normal dependency of the test-only crate. The proxy runs on `uv run --no-project --managed-python`, because a plain `uv run` picks a system Python 3.12 with OpenSSL 3.0.13 when one is installed, as on `ubuntu-latest`. Python is started directly rather than under uv so that stopping the proxy stops Python. The relay gets a per-run `PIGEON_COORDINATOR_MLDSA65_SEED_HEX` so it restarts on its own state. `tls_proxy.py` gained `--only-group`. `pigeon_client::relay::wire` is public so the harness's probe reuses the typed frames. `e2e.yml` is a reusable workflow: `relay.yml`'s `image` job needs it, and it also runs on pull requests that change the harness itself. The relay image (0.5.5) mounts the new crate's manifest. `rust.yml` lints and unit-tests the crate.
- [x] Builds: the harness, and the 1:1 scenarios today's engine supports: pairing by card (mutual, with crossing KeyPackages), 1:1 both ways, a message request accepted, delivery receipts, and redelivery after a client crash (frame kept, because the disposition is `Retry`). The crash is a directory where the vault writes its next checkpoint, so the save fails even for root. A probe takes the envelope as the peer, the engine returns `Retry`, and the probe hangs up without acking. After a restart the message arrives once, and Alice sees the receipt. Without the injected fault the scenario fails (`left: Consumed, right: Retry`). Plus C-3's `classical_only_proxy_is_refused_with_a_post_quantum_hint` (proxy with `--only-group prime256v1`. The status names `X25519MLKEM768`, and the handshake ends in EOF, not an alert). Safety numbers are checked equal in both 1:1 scenarios.
- [x] Result: `scripts/e2e.sh` on a Mac or Linux box with cargo and uv prints each scenario and its latency and exits 0. No Xcode, no simulator. Mac: 5 to 7 s once built. Clean `ubuntu:24.04` container (aarch64, non-root, rustup and uv only, system Python 3.12 with OpenSSL 3.0.13 also installed): exit 0, all 5 scenarios, `proxy Python: 3.15.2 OpenSSL 3.5.10`, suite 31 s.
- [x] Unit: fixture self-tests: the relay restarts on the same state dir and keeps an undelivered envelope (`the_relay_restarts_on_the_same_state_dir_and_keeps_an_undelivered_envelope`, with the sender reconnecting and getting the receipt). The proxy refuses to start when its OpenSSL is older than 3.5, with a message naming uv (`require_post_quantum_openssl`, unit tests for 3.0, 3.4, 1.1.1, and LibreSSL. Seen live in the container before the `--managed-python` fix: `the TLS proxy's Python links OpenSSL 3.0.13 ...`)
- [x] Live: the CI job on `ubuntu-latest` is green, and its log shows the proxy's OpenSSL version 3.5 or newer and every scenario passed. Locally, `scripts/e2e.sh` passes three times in a row (flake check). CI: the "End-to-end suite" job on PR #211 passed (run 47427002600). Its log shows `proxy Python: 3.15.2 OpenSSL 3.5.10` and all 5 scenarios ok. Locally: three runs in a row passed on the final code, and no relay or proxy process was left after them.
- [ ] Perf: suite wall time on `ubuntu-latest`, baseline from the first green run. Fails above 10 minutes (the suite step has `timeout-minutes: 10`). First-message and reply latency: explain the 369 ms and 196 ms debug numbers by profiling one run (release build and a span log) before either becomes a gate. Then gate at 1.5x the explained release-build median. Baseline: 73 s on `ubuntu-latest` (`scripts/e2e.sh` after the cached build step. The job took 3m13s). Not done: no latency gate yet. Measured, debug, loopback, one run each: on `ubuntu-latest`, first message 606 ms and reply 164 ms. On an Apple M5 Pro, over three runs, first message 137 to 237 ms and reply 85 to 141 ms. Profiling is left for a follow-up.

## C-5. Acked event stream. History moves to the CLI

- [x] Depends on: C-4
- [x] Edits: `Engine` becomes `Client`. `Notice` becomes `Event { id, body }`. `next_event()` and `ack(id)`. The client acks the core's events only after the host acks. Contact directory (name, relays, trust) under its own sealed label. The CLI stores history in its vault and acks after sealing it. The harness uses events. As built: `Client::next_event` returns the oldest unacknowledged event and returns it again until `ack`. Core events with nothing for a host (UI toggles, unidentifiable senders, group events, as before) are settled inside the client. The delivery receipt to the sender is sent on `ack`, with a command id derived from the event id, so a retry is absorbed by the core. A relay's storage receipt becomes a `Sent { message_id }` event (id `sent:<item>`). The core forgets the outbound item only when the host acks it, and until then the item is not deposited again. The directory is `directory.sealed`. The CLI's history is `history.sealed`. Both fall back to the legacy `app.sealed`, so a vault written by the previous build opens with its contacts and history. The hub's channel carries `Update::{EventsReady, Status}` instead of notices. C-6's routing and C-12's per-relay deposits and card refresh are kept.
- [x] Builds: the at-least-once contract from ADR 0006
- [x] Result: the CLI shows the same messages and receipts as before. A host that crashes before `ack` gets the event again on reopen.
- [x] Unit: `an_unacknowledged_event_is_redelivered_after_reopen_with_the_same_id`, `an_acknowledged_event_is_never_redelivered`, `a_duplicate_ack_is_a_no_op_and_an_unknown_id_is_an_error_naming_it`, plus `the_delivery_receipt_waits_for_the_host_ack`, `a_message_is_sent_once_the_relay_stores_it_and_the_host_acknowledges`, and the legacy-label reads for the directory and the CLI history.
- [x] Live: `host_crash_before_ack_redelivers_the_event` passes: Bob's host records the message, the peer is dropped before `ack` and reopened, the same event (id and body) comes back, the host keeps one copy, and Alice gets the receipt only after Bob acks. The C-1 CLI live check (two homes, local relay over `ws://`: init, card, relays, add, contacts, send as a request, listen, accept, reply, history with `✓✓`, `safety --verified`, three error paths) prints identical transcripts from trunk's binary and this branch's after replacing paths, cards, ports, member ids, and safety numbers. Vaults written by trunk's binary open in this branch's with the same history and contacts. `scripts/e2e.sh` passed three runs in a row on the final code, all 11 scenarios, including C-12's relay scenarios.
- [x] Perf: sealed writes per received message, counted with a test-only counter on `Vault::store`. Trunk's engine: 4 (core apply, app state with history, receipt, event ack). This branch: 3 in the client (apply, receipt, ack) plus the host's one history write, 4 in all. `receiving_a_message_takes_at_most_one_sealed_write_more_than_before` fails above 5. Latency, debug, loopback, Apple M5 Pro, three E2E runs on the final code: first message 161 to 282 ms, reply 78 to 92 ms, within C-4's measured range (137 to 606 ms and 85 to 164 ms).

## C-6. Pure routing table

- [x] Depends on: C-4
- [x] Edits: `pigeon_client::route::route` maps every `OutboundKind` to an `Action` (pairwise, whose links are relay, relay plus nearby when reachable, nearby when reachable, or nearby only, and also group append, registration, control, coordinator submit, coordinator fetch, welcome deposit, welcome fetch, and invite publish) or an `Unroutable` reason, including `NoTransport` for the three kinds no transport serves raw (join request, join material, Welcome). `route::inbound` and `route::failure_disposition` map inbound frames and core errors to a `Disposition`. `Engine::pending_deposits` and `Engine::receive` (in `engine/`, not `client/`, which C-5 has not made yet) use them in place of the pairwise filter and `is_permanent`.
- [x] Builds: one owner of the routing rules, matching `PigeonCoreWire.swift`, `PigeonWelcomeDrop.swift`, `PairwiseRelayTransport`, `PairwiseMeshBridge`, `GroupInviteRelayTransport`, and `TransportMessageDisposition`. Divergences from the app are listed in the PR.
- [x] Result: no behavior change for 1:1: the existing engine tests and the C-4 suite pass unchanged. Other kinds become typed actions the transport can serve.
- [x] Unit: 33 tests in `pigeon-client/src/route/tests/`: every kind through an exhaustive table (a new kind fails to compile), valid and malformed items per kind (wrong destination length, empty payload, wrong version, bad keys and URLs), which check wins when several fail, and every core `Error` variant's disposition from an exhaustive `match` with no wildcard.
- [x] Live: `scripts/e2e.sh` passes (5 tests, 21 s).
- [x] Perf: n/a. A pure function on a path dominated by network round trips. The C-4 latency gate covers it.

## C-7. Golden relay frame corpus

- [x] Depends on: C-0
- [x] Edits: `proto/relay/mailbox-v5/*.json` and `proto/relay/group-v9/*.json`, one file per frame in each direction, with a README naming the protocol versions. Relay tests parse each client frame and serialize each server frame to the corpus bytes. The Rust client's `wire.rs` tests do the reverse. Swift `PigeonTests` encode and decode against the same files, read from the repository path
- [x] Builds: one set of fixtures that all three implementations must match
- [x] Result: changing a frame in any one implementation fails that implementation's tests until the corpus and the others change too
- [x] Unit: the three test suites above. Mutation check: renaming one field in a relay frame fails relay, Rust client, and Swift tests (show the three failures in the PR, then revert).
- [ ] Live: `swift.yml`'s existing simulator job runs the Swift corpus tests in CI (CI already has simulators. The harness does not). `scripts/live-relay-test.sh` stays as the opt-in local check that the app itself talks to a real relay.
- [x] Perf: n/a

## C-8a. Group relay connection

- [x] Depends on: C-5, C-6
- [x] Edits: a port of `GroupRelayTransport`, `GroupRelayConnection`, `GroupRelayProtocol`, `GroupRelayDecoding`, `GroupRegistrationAdmission`, and `GroupRelaySocket` to Rust: hello (protocol 9), register with admission work, authenticate and auth (capability challenge signed by the core), append, fetch, advance only after durable core consumption, wake, replace capabilities, revoke. Reconcile connections from each snapshot, including a replacement registration on a new coordination id. As built: `group_relay/plan.rs` (which connections, as a pure function of the snapshot), `connection.rs` (one connection's queue and in-flight request, no I/O), `session.rs` (the socket), `admission.rs`, `wire.rs`. The hub starts and kicks them. Also needed: `CliIdentity` makes and seals each group's capability and recovery keys on first use, as the app's `CoreIdentityProvider` does (it refused them before, so no group could form). A `GroupMessage` event, so a host sees group texts. A `harness` feature giving `pigeon-e2e` raw core access to create groups until C-9. Group items the relay stored are acknowledged to the core at once, as the app does, with no `Sent` event. C-9 decides whether hosts see one. Every Swift reconcile rule, where it lives in Rust, and the deliberate divergences are listed in the PR.
- [x] Builds: group traffic between clients over the group relay
- [x] Result: the client can carry every group outbound kind except the coordinator and Welcome drops
- [x] Unit: the admission solver matches the relay's verifier on fixed vectors (`the_solver_finds_the_relay_verified_answer_for_each_fixed_vector`, vectors from a separate Python port of the verifier. The relay's `the_client_admission_vector_passes_the_relay_verifier` checks the 18-bit one). The cursor advances only after the core applied (`the_cursor_advances_only_after_the_core_applied_every_entry`). Reconnect resumes from the cursor (`a_reconnect_resends_the_request_in_flight_and_then_fetches_from_the_relay_cursor`). A group with no pending work closes its connection (`a_connection_with_no_active_group_and_no_pending_work_closes`). 13 plan, 12 connection, 4 wire, and 5 admission tests in all, plus the group half of the frame corpus.
- [x] Live: harness scenario with three peers whose group is created through the core directly (the API comes in C-9): each sends one message. Pass: every peer receives the other two exactly once. Then restart the relay. Pass: a message sent while it was down arrives after restart. `three_peers_each_receive_the_other_two_group_messages_exactly_once` and `a_group_message_sent_while_the_relay_is_down_arrives_after_it_restarts`. The harness carries the Welcome drop until C-8c.
- [x] Perf: admission solve time at the relay's default 18 bits, release build, median of 20. Fails above 1 s. Group message latency over the relay with three peers. Baseline is C-4's 1:1 reply latency. Fails above 3x. Admission: median 18.8 ms, slowest 100 ms (Apple M5 Pro, `admission_at_the_relays_default_18_bits_takes_under_a_second_at_the_median`). Latency, debug, loopback: the scenario measures both in the same run, seven rounds each, and fails if the group median is over 3x the 1:1 median: group 511 ms, 1:1 439 ms. Both are above C-4's 1:1 numbers because each host acknowledges every event with a sealed checkpoint write of a larger core state, on a loaded machine.

## C-8b. Coordinator

- [x] Depends on: C-8a
- [x] Edits: coordinator key fetch, candidate submit, candidate fetch, relay-signed receipts into the core. As built: `group_relay/coordinator.rs` (the anonymous key fetch, a submission's receipt, a page of candidates), the coordinator frames in `wire.rs`, submit and fetch effects in `plan.rs`, and coordinator fetches in `connection.rs`: after connecting and after a `wake`, after the group's coordinator sequence, then after each page's last sequence. A replacement registration's connection reads the new coordination id's log from sequence 0. The harness creates groups with the relay's real coordinator key. Two fixes the live scenario needed: a receipt that does not follow the core's last one (another admin's candidate was ordered first) is no longer an error that resubmits forever. The submission is acknowledged and the candidates are fetched. And in `pigeon-core`, only the admin whose commit was ordered sends the relay its new capabilities. Every admin did, the relay refused all but the first, and the others could not authenticate again.
- [x] Builds: commits ordered by the relay coordinator, as the app does
- [x] Result: membership changes land in one agreed order for all members
- [x] Unit: `a_receipt_signed_by_another_key_than_the_groups_coordinator_is_refused` and `two_admins_competing_candidates_resolve_to_the_first_ordered_on_every_peer` (three in-process clients, this test as the coordinator), plus connection tests for fetch scheduling and the group corpus's coordinator frames. In the core, `only_the_committing_admin_moves_the_relay_to_a_commits_capabilities` fails before the fix.
- [x] Live: `two_admins_commit_at_once_and_every_peer_ends_on_one_order_with_both_changes`: Alice renames and Bob promotes Carol on the same epoch. Exactly one lands first, every peer ends on the same epoch, revision, and coordinator sequence. The harness retries the losing change, as a host would, and it lands. The core retries only invitee batches by itself. `a_commit_made_while_the_relay_is_down_is_ordered_after_it_restarts` covers a relay restart mid-sequence.
- [x] Perf: n/a beyond C-8a's latency gate

## C-8c. Welcome drops

- [x] Depends on: C-8a
- [x] Edits: deposit and fetch Welcome drops (ADR 0005). A fetched Welcome is applied as an inbound `GROUP_WELCOME`. A missing drop settles the fetch item. As built: `group_relay/welcome.rs` ports the app's `GroupWelcomeFetcher` (one task per pending fetch item, each fetch on its own short-lived unauthenticated socket with the group frame limit, backoff on failure). A Welcome deposit is one more effect on the group's authenticated connection, delivered when the relay answers `welcome_deposited` for its locator. `Client::settle_welcome_fetch` matches the app's `settleWelcomeFetch`: the core checks the hash (`pigeon/welcome-drop/v1`). Bytes it refuses, and a drop the relay no longer has, end the fetch with a status line. A persistence, entropy, or serialization failure keeps it. The harness no longer carries the drop. The Welcome drop frames join the client's half of the group frame corpus.
- [x] Builds: groups larger than a mailbox entry can form over the relay
- [x] Result: a new member joins from a locator notice
- [x] Unit: `a_fetched_drop_whose_hash_does_not_match_the_notice_is_refused`, `a_drop_the_relay_no_longer_has_ends_the_fetch_and_is_reported`, `a_fetched_drop_joins_the_group_and_ends_the_fetch` (two in-process clients through the core), plus connection tests for the deposit confirmation and the wire and corpus tests for the five frames.
- [x] Live: covered by C-9's 13-member scenario. Also here: `a_group_whose_welcome_exceeds_a_mailbox_entry_forms_over_the_relay`, an owner and 13 members formed through `pigeon-client` over the relay. The relay holds one drop of about 288 KB, over a mailbox entry's 262,144 base64 characters, and every member receives the owner's group message. The relay admits 32 sockets per address and every harness peer connects from loopback, so the members keep their mailboxes on a second relay.
- [x] Perf: n/a here. C-9 measures formation time

## C-9. Groups API

- [x] Depends on: C-8b, C-8c
- [x] Edits: `create_group`, `add_members` (batched), `remove_member`, `leave`, `send` to a group, group events. As built, in `pigeon-client/src/client/group.rs`: `groups`, `group`, `create_group(name, contacts, relay_url, coordinator_key)` (the core batches a large creation), `send_group_text`, `add_group_member`, `remove_group_member`, `promote_group_admin`, `demote_group_admin`, `rename_group`, `leave_group`, `dissolve_group`. Group and member ids are hex. `add_members` is `add_group_member`: after creation the core adds one member per commit and refuses a second while one is pending, so the API takes one contact and answers `GroupError::Busy`. `create_group` returns nothing: the core picks the group id and does not show a pending creation in its snapshot, so the host learns the id from `GroupCreated`. Events: `GroupCreated`, `GroupMessage` (another member's text only. A host's own text is not echoed, as for 1:1), `GroupActivity` (reactions), `GroupChanged { by, change: GroupChange }`, `GroupInviteeNotAdded`, `GroupSecurityWarning`. Group texts get `Sent` events: a group text the relay stored stays pending in the core, and out of the relay plan, until the host acks `Sent`, as for 1:1. Delivery progress (`GroupDeliveryChanged`) is settled without an event, because the client does not flush group receipts yet. Refusals are `ClientError::Group(GroupError)`, mapped from the core's policy errors where the core decides. The `harness` feature is gone, and `pigeon-e2e` uses only the public API. `Group::change_pending` also covers a capability change that the group relay has not confirmed, so the catch-up scenario from #231 needs no core access.
- [x] Builds: the public group API
- [x] Result: a host creates a group and its members chat
- [x] Unit: `a_group_name_the_core_refuses_is_an_invalid_name_error` (empty, leading or trailing space, double space, a bidi control, 65 characters), `a_roster_or_relay_the_group_cannot_have_is_refused_by_name` (duplicate, an outgoing request, a contact whose chat has not opened, 128 others, an `http://` relay), `group_events_reach_the_host_and_this_devices_own_texts_do_not` (`GroupInviteeNotAdded` maps with the member id and reason. Every policy kind maps. Own texts and delivery progress map to nothing), `a_group_texts_sent_event_names_its_id_and_the_core_keeps_it_until_the_host_acks`, `sending_to_a_group_this_device_is_not_in_names_the_group`. The core's `an_invitee_that_cannot_be_added_is_dropped_with_an_event` covers the event's emission. The client test covers how it reaches the host.
- [x] Live: (1) three peers form a group and chat. Pass: every message arrives exactly once at each other peer. (2) Thirteen peers, created by one owner. Pass: all 13 are members, and no Welcome travelled in a 1:1 chat (relay drop count is 1). (3) The owner restarts mid-batch. Pass: no member is added twice. As run: (1) `three_peers_each_receive_the_other_two_group_messages_exactly_once` through the API. Each sender also gets `Sent` with the id `send_group_text` returned. (2) `a_group_whose_welcome_exceeds_a_mailbox_entry_forms_over_the_relay`: 13 members plus the owner, every member in the roster once and joined once, no `MemberAdded` after creation, one drop of 288,606 bytes, and the owner's text arrives once at each member. (3) `an_owner_that_restarts_while_the_group_forms_adds_no_member_twice`: 13 members. The owner crashes once after every join request was stored and before its `Sent` acks, so every request goes again, and once after the group exists on its device, before members joined. It passes with the same checks as (2). `membership_changes_reach_every_member_in_coordinator_order` (add, promote, demote, rename, leave, remove, dissolve, four peers) passes and runs in `scripts/e2e.sh` (#232).
- [x] Perf: 13-member formation time over the relay against the in-process `thirteen_members_join_without_a_welcome_in_any_chat`, measured on the same machine in this PR first. Fails above 3x. A release-workflow 128-member run against the 73.0 s in-process baseline fails above 219 s. As run, on an Apple M5 Pro: in process, debug, 24.5 to 27.3 s over three runs, which includes setting up 13 contacts (release: 1.03 to 1.23 s). Over the relay, debug, formation alone: 23.0 to 24.8 s in the three gate runs of `scripts/e2e.sh`. The scenario fails above 3 x 27.26 s. Not done: the 128-member release-workflow run. The relay admits 32 sockets per address, and each harness peer connects from loopback, so 128 members need their group sockets spread across several relays, which a group (one relay) cannot do.

## C-10. Invite links

- [x] Depends on: C-9
- [x] Edits: invite inbox transport (`invite_publish`, `invite_subscribe`, challenge signed by the core). `create_invite`, `revoke_invite`, `join`, `decide_request`. Welcome notice delivered through the reply inbox. As built: `pigeon-client/src/invite/` ports the app's `GroupInviteRelayTransport` (one reader per inbox the core still needs, one publisher per relay, one envelope at a time, the core forgets an envelope only after `published`). `client/invite.rs` adds `create_invite(group, InviteMode, expires_at_ms)`, `invites`, `revoke_invite(link)`, `decide_request(link, request_id, approve)`, `join(link)`, and `joins`, with refusals as `ClientError::Invite(InviteError)`. Links are the app's `https://pigeonwire.app/group#ticket=<base64url>`, never a QR (PQ-6b). Requests to join are read from `invites()`, as the app reads its snapshot. No host event was added. The invite frames join the client's half of the mailbox corpus. Also needed: the mailbox socket helpers moved to `relay/socket.rs` (a pure move, its own commit), so `relay/mod.rs` stays under 500 lines. The relay asks no admission work for invite publishes. It limits them to 12 a minute per address. Divergence from the app: an envelope the core already applied (a crash between the core commit and the relay ack) is acked, where the app's transport keeps it and reconnects forever. An inbox whose link has expired is not read.
- [x] Builds: joining a group from a link without being a contact
- [x] Result: a stranger with a link asks to join, the admin approves, and the stranger joins
- [x] Unit: a revoked or expired ticket is refused by name. A full group reports `Full`. As run, in `client/tests/invites.rs` with the test carrying envelopes and ordering commits: `an_expired_or_revoked_link_is_refused_by_name_and_its_inbox_is_not_read` (`Expired`, `AlreadyAsked`, then `UnknownInvite` for a second revoke and for a decision on the revoked link), `a_private_request_joins_after_approval_and_a_second_request_from_a_member_is_full` (the whole private join through the Welcome drop. A second request from the new member is answered `Full` on both sides), `a_link_round_trips_and_text_that_is_not_one_is_refused_by_name`, `an_envelope_the_core_already_applied_is_consumed_again`. Not covered: `Full` from a group of 128. The core gives that and a request from a member the same answer, and 127 joins do not fit a unit test.
- [x] Live: harness scenario with a public link and an approval link. Pass: the joiner is a member and receives the next message. A revoked link's request never reaches the admin. As run, `pigeon-e2e/tests/invites.rs`: a stranger joins by public link and texts flow among the owner, a contact member, and the stranger, with no contact added on either side and every invite envelope read. A private link with one request approved (Ada joins, texts both ways) and one declined (Bea sees `Declined` and has no group). A revoked public link whose request stays unread on the relay (the relay's invite store holds it 3 s later), then the same stranger joins by a live link. Mutation check: with readers kept after their inbox is gone, the revoked scenario fails (`nobody read the request`, `left: 0, right: 1`). Each scenario stays under the relay's 12 invite deposits a minute per address. `scripts/e2e.sh` passed three runs in a row (310, 321, 556 s).
- [x] Perf: join time from link to first received message. Baseline is a contact's join in C-9. Fails above 2x. As run, in the public-link scenario, debug, loopback, Apple M5 Pro: by link 2.53 to 2.66 s. The baseline, a contact joining as the group is created, to its first message, 1.79 to 4.07 s, in the same three runs. The scenario fails above 2x the baseline it measured.

## C-11. Message requests and blocking

- [x] Depends on: C-5
- [x] Edits: `accept_request`, `decline_request`, `block`, `unblock`, request events. As built, in `pigeon-client/src/client/contacts.rs`: `requests()` lists waiting requests and `blocked()` lists blocked members by name, from a `blocked` list in the sealed directory (the core's checkpoint holds only member ids and is the enforcement). The request event is the existing `Message { request: true }`. No second event was added. Blocking or declining settles the member's unacknowledged events, so none reaches the host later, and a late `ack` of one is a no-op. Adding a blocked member's card unblocks them, as the core does. `receive` returns `Received { Applied, Unusable, Refused(ClientError) }`, so the core's cap on waiting requests comes back as `ClientError::RequestsFull`. The hub consumes the frame and reports the error as a status line. Also needed, each its own `fix(client)` commit: registration used a command id derived from the card, so re-adding a card after a block or decline replayed an applied command and registered nothing. And a reply to an outgoing request left the directory saying "request" while the core said "contact", so the requester could not answer. No CLI commands (the plan names none).
- [x] Builds: the core's request, block, and unblock commands as API
- [x] Result: a host can let users block strangers and keep them blocked
- [x] Unit: `a_blocked_members_key_package_opens_no_chat_and_other_delivery_continues` (Mallory blocks and re-adds Bob to send a fresh KeyPackage: consumed, no event, no Welcome, no core contact. Carol's request still arrives. The block survives reopen), `unblock_followed_by_a_fresh_key_package_opens_a_chat`, `adding_a_blocked_members_card_unblocks_them_and_the_chat_opens` (both directions), `the_request_cap_refuses_a_stranger_with_a_typed_error_until_one_is_declined` (the 51st KeyPackage is `Refused(RequestsFull)` and consumed. After a decline the next is admitted), `a_declined_request_is_forgotten_with_its_unacknowledged_events`, `blocking_drops_the_members_unacknowledged_events_and_their_later_frames`, `an_incoming_request_is_listed_until_it_is_accepted`. The two fixes failed these before: `Core(InvalidKey)` on the re-added card, `Core(InvalidSignature)` on the reply.
- [x] Live: `pigeon-e2e/tests/requests.rs`. Mallory's second request needs a fresh KeyPackage (one introduction per request), so she blocks and re-adds Bob, as the app test `testBlockedIdentityCannotReopenAChatOrStallOtherDelivery` does. Pass: Bob records nothing more from Mallory, Carol's later request arrives, and a probe on Bob's mailbox after he goes offline finds it empty within 2 s, so Mallory's copy was consumed. Mutation check: with `block` sending a plain remove, the scenario fails (`left: 2, right: 1`). Unblock: Bob adds Mallory's card. They message both ways with receipts and equal safety numbers. Decline: forgotten, not blocked, mailbox empty. `scripts/e2e.sh` passed three runs in a row (60, 27, and 27 s, 14 scenarios). Unblocking by card after the blocked member asked again while blocked, which left the chat unopened when her member id was the higher one, is fixed in the core's KeyPackage crossing rule (issue #219) and pinned for both id orders in `requests.rs`.
- [x] Perf: n/a. The cap unit test takes about 40 s in a debug build: Bob opens 50 MLS chats.

## C-12. Relay restart, multiple relays, relay change

- [x] Depends on: C-4
- [x] Edits: `pigeon-e2e/tests/relays.rs`, harness helpers (`Relay::kill`/`resume`, `World::another_relay`, `Peer::go_offline`/`set_relays`/`forget_events`, shared `scenario` helpers). The operator widened the brief: a relay change means the old relay is retired, contacts reach the user on the new one, and nothing is lost or shown twice. Client bugs the scenarios expose are fixed in `pigeon-client`, each in its own `fix(client)` commit with its scenario as the failing-first pin.
- [x] Builds: (1) the relay is killed with deposits in flight and restarted. (2) Alice and Bob receive on different relays, and Bob's card lists two relays while the first is down. (3) Bob moves relays with `set_relays` and an overlap, and a characterization of dropping the old relay before contacts have the new card. Not built: sharing a `RelayRecommendation`. The client cannot send one, and in the app it suggests a relay for the recipient's own use rather than announcing a move, so contacts learn new relays from the new card.
- [x] Result: three client bugs fixed. A deposit whose write failed when the relay died waited 30 s for the resend timer (lost past the scenario's deadline in 3 of 3 runs). Adding a newer card for an existing contact left their relays unchanged. Deposits went only to the first relay on a card. Gaps that need a decision are issue #214: a message stored on a relay the recipient dropped waits there until they read it again. There is no move announcement. A KeyPackage before the chat opens still uses only the first relay.
- [x] Unit: `a_newer_card_moves_delivery_to_its_relays_and_keeps_trust` (fails before the fix: `left: ["wss://old.relay.example/ws"]`) and `a_message_goes_to_every_relay_on_the_card_and_either_receipt_retires_it` (both copies `Consumed`, one notice, a second receipt is harmless)
- [x] Live: (1) Pass: 5 messages stored before the kill, 5 sent as it died, 5 sent while it was down. All 15 arrive exactly once and Alice gets a receipt for each. (2) Pass: both ways across relays. With Bob's first relay killed, Alice's message arrives through the second, and after the first returns nothing shows twice. (3) Before the change: a message sent while Bob was offline arrives from the old relay once he lists both. During the overlap: arrives once. After the new card and the old relay killed: Alice's message and Bob's reply both arrive, each message once, all delivered. Dropped before contacts updated: the message is stored on the old relay (Alice sees it sent), does not arrive on the new one, and arrives once when Bob lists the old relay again. `scripts/e2e.sh` passed three runs in a row (15 to 19 s each).
- [x] Perf: relay restart to the first redelivered message, debug, loopback, Apple M5 Pro: 114, 121, and 127 ms over three suite runs (baseline). The scenario fails above 35 s.

The post-quantum database cutover (`durable/cutover.rs`) is not repeated here.
`cutover_tests.rs` covers it on real SQLite files, and no current client can
hold pre-cutover state.

## C-13. UniFFI bindings and the Swift SDK

- [x] Depends on: C-9, C-10, C-11, C-14
- [x] Edits: `pigeon-ffi` exposes the `Client` API (async functions, an event callback with ack, `SealedStore` and identity as foreign traits). `build-xcframework.sh` emits a second product. `Pigeon/PigeonClientSDK` is a Swift package with a thin facade. `scripts/e2e.sh --swift` runs its tests on the macOS host against the harness relay. As built: `pigeon-ffi/src/sdk/` behind an `sdk` feature, so the app's product is unchanged (its bindings manifest is identical) and links no tokio or relay code (ADR 0006 keeps UniFFI in this one crate). `MessagingClient` is created or opened from a `MessagingConfig` (storage directory, passphrase, optional `relay_ca_file`) and owns the vault, the `Client`, and, while started, a two-thread tokio runtime with the hub. Events use the pull contract the brief allowed, not a callback: `async next_update()` plus `next_event()` and `ack(id)`, so a host that is slow or crashes cannot lose an event inside a callback. `create_group` is async and reads the coordinator key itself. Ids are hex. Errors are one `MessagingError` with the client's messages. No foreign `SealedStore` or identity: `pigeon-client` seals through its concrete `Vault`, and making that a trait is a client refactor of its own. The host gives a directory and a passphrase, and the facade's `KeychainPassphrase` keeps a random one in the Keychain (this device only, after first unlock). The facade also adds `updates` (an `AsyncStream`), `drainEvents`, and a `KeyDirectory` protocol for vouched contacts. `--swift` serves the relay through a new `pigeon-e2e` example, `world`. The package and its files are MPL-2.0 (`LICENSING.md` row). Not solved, and stated in the package README: iOS suspends the client's tokio threads and sockets in the background.
- [x] Builds: Swift apps can embed Pigeon without the Pigeon app
- [x] Result: a Swift test target sends and receives through a real relay. As run, three Swift SDK clients rather than a Rust `Peer`: the SDK is `pigeon-client` underneath, so a Rust peer adds no second implementation, and the harness's Rust scenarios already pair `pigeon-client` peers.
- [x] Unit: `pigeon-ffi/tests/sdk.rs` (8, `--features sdk`) and `MessagingClientTests` (7, Swift): contacts and every trust level, equal safety numbers, requests, block and unblock, wrong passphrase, `Busy`, `AlreadyExists`, `NotInitialized`, unknown ids, malformed input, a non-`wss` group relay, start and stop twice, the Keychain passphrase made once and read back. A failed vault write (a non-empty directory where the next sealed generation goes) comes back as `MessagingError.Storage` from Swift and from Rust. Not every `EventBody` variant crosses in a test. The live test covers `message`, `sent`, `delivered`, `groupCreated`, and `groupMessage`.
- [x] Live: `scripts/e2e.sh --swift`, macOS host, no simulator. `LiveRelayTests`: Ada and Bob swap cards and message both ways with `sent` and `delivered`. Ada makes a group with Bob, texts reach Bob. Cy, not a contact, joins by public invite link and his text reaches Ada and Bob. The group has the three members. Passed, 2.2 s for the test.
- [x] Perf: XCFramework size, baseline the trunk `PigeonFFIBindings.xcframework` measured first. Fails if the SDK product exceeds it by more than 25%. First-message latency from Swift. Fails above 1.5x the Rust peer's. Size, measured as what each product adds to a linked app rather than the static archives (which hold code dead stripping removes, such as the `uniffi` CLI's parser): `scripts/measure-sdk-size.sh` links each `aarch64-apple-ios` lib into an empty iOS 26 executable with `-dead_strip`, keeps every UniFFI function of the product's surface (141 for the app bridge, 147 for the SDK), strips it, and subtracts the empty executable. It adds the `-O` whole-module object size of the product's Swift layer. Pigeon is arm64-only, so app thinning leaves this one slice. Deterministic: two runs gave identical bytes. Before, both built with `release`: the app bridge adds 5,502,461 bytes, the SDK 10,189,217 (+85%). The SDK's extra 4.4 MB was aws-lc's C (1.7 MB), `pigeon-client` (0.95 MB), rustls (0.47 MB), tokio (0.26 MB), and the generics they instantiate, from the link map. After, the SDK built with the `sdk` profile (fat LTO, one codegen unit, `opt-level = "z"`, Argon2 and BLAKE2 kept at 3) and relay TLS built for TLS 1.3 only: the SDK adds 6,795,697 bytes, +23.5% against the app bridge as it ships. Passes, with a caveat: built the same way, the app bridge adds 3,943,165 bytes and the SDK is +74% over it. The gap is the TLS stack, async runtime, and relay client the app gets from iOS and Swift, and ADR 0002 needs aws-lc for `X25519MLKEM768`. `opt-level = "z"` made Argon2id 43% slower (median of 5 interleaved runs, 136 against 95 ms, 64 MiB and 3 passes, macOS host), so the profile keeps Argon2 and BLAKE2 at 3. Latency, release SDK against a debug relay, loopback, Apple M5 Pro, one run: first message 46 ms, reply 47 ms. The Rust peer in the same session, debug client, `one_to_one.rs`: first message 223 ms (including the KeyPackage and Welcome), reply 84 ms. The comparable number is the reply, a message on an open chat: Swift 47 ms against Rust 84 ms, within 1.5x. The Swift first message is timed after both clients went online, so it does not include the chat opening, and the two builds differ (release against debug). This is one run, not a gate. With the `sdk` profile, one run: first message 60 ms, reply 41 ms, still within 1.5x.

## C-14. Directory-vouched contacts and trust levels

- [x] Depends on: C-5
- [x] Edits: ADR 0007. `TrustLevel`. `Introduction::Directory(attestation)` takes card bytes, a directory name, and an account id. `DirectoryKeyChanged` event. Trust stored in the contact directory. As built: the ADR is 0008 (0007 became the MPL relicense). The entry point is `Client::add_vouched_contact(&Attestation)`, with `Attestation::new(card, directory, account)` parsing the card and refusing an empty, oversized, or unprintable directory name or account id. `add_contact` keeps its signature, so no `Introduction` enum. `Contact::verified` became `Contact::trust`, and a directory sealed with `verified` reads as before. The directory also keeps which member each directory account named and the key changes the host has not acknowledged. Vouching accepts a request already waiting from that member and refuses a blocked member. The CLI shows `[vouched by <directory>]` and prints a key change. It has no directory of its own.
- [x] Builds: the identity-trust hook for host key directories
- [x] Result: a host can add contacts from its own account system, and the user can still see that this is weaker than a QR swap
- [x] Unit: a vouched contact starts at `DirectoryVouched`. Only `mark_verified` reaches `VerifiedInPerson`. A remapped account produces `DirectoryKeyChanged` and a second contact, and the first keeps its level. The safety number is identical on both sides at every level. In `pigeon-client/src/client/tests/trust.rs`: `vouched_contacts_message_each_other_without_a_request`, `only_a_compared_safety_number_makes_a_vouched_contact_verified_in_person` (re-vouching and re-adding the card in person leave it vouched. After `mark_verified`, vouching again keeps `VerifiedInPerson`, also after reopen), `a_remapped_account_adds_a_second_contact_and_a_key_change_event` (the event survives reopen until acked, a second ack is a no-op, the same key again raises nothing), `vouching_for_a_waiting_requester_accepts_their_request`, `a_directory_cannot_vouch_for_a_blocked_member`, `an_attestation_must_name_a_printable_directory_and_account`, `a_contact_sealed_before_trust_levels_keeps_its_verification`. Registering vouched contacts as requests, or dropping the key change, fails two of them.
- [x] Live: harness scenario where a fake directory maps two accounts. Pass: the peers chat. The levels are reported as above. After a remap the old chat is unchanged and the new member id is a separate contact. `pigeon-e2e/tests/trust.rs`: `vouched_contacts_chat_without_a_request_and_report_their_level` (Bob's first message from Alice has `request: false`), `comparing_safety_numbers_upgrades_a_vouched_contact_and_it_never_falls_back`, and `a_remapped_account_is_a_separate_contact_and_a_loud_event` (the directory maps Bob's account to Mallory's card: Alice's host gets `DirectoryKeyChanged`, the verified Bob contact is unchanged, Alice's next message reaches Bob and not Mallory).
- [x] Perf: n/a (the directory lookup is the host's)

## C-15. Embedding guide, versioning, packaging

- [x] Depends on: C-13 and the licensing decision
- [x] Edits: `docs/pigeon-client/` (overview, Rust quickstart, Swift quickstart, event contract, trust levels). `zensical.toml` nav. `docs/RELEASING.md` gains `pigeon-client` semver (0.x, a minor bump for each breaking API change) and the relay protocol versions it speaks. `LICENSING.md` states the chosen license. As built: the pages live in `pigeon-client/docs/`, symlinked as `docs/pigeon-client`, like the other crates' docs. Every code block is a `pymdownx.snippets` include of `pigeon-client/examples/quickstart.rs` or `Pigeon/PigeonClientSDK/Tests/PigeonClientSDKTests/QuickstartTests.swift`, so no sample exists only in prose. `PigeonClientSDK` has its own version (`Pigeon/PigeonClientSDK/VERSION`, 0.1.0) under the same policy. `LICENSING.md` already stated MPL-2.0 from the relicense and needed no change. Packaging: `scripts/package-sdk.sh` zips the XCFramework, computes its SwiftPM checksum, writes a package whose `binaryTarget` downloads the zip from the release `sdk-v<version>`, and builds a copy against the local zip. `.github/workflows/sdk.yml` runs the E2E suite and `scripts/e2e.sh --swift`, then packages, and attaches to an existing release only when asked. Nothing was published. The package README now points at the guide, and the docs site gains `pigeon-client` rustdoc.
- [x] Builds: what an integrator such as Inner Swings needs to start
- [x] Result: a reader can embed the SDK from the docs alone
- [x] Unit: doc examples compile. The samples are an example and a Swift test rather than doc tests: `cargo clippy --workspace --all-targets` and `cargo test --workspace` build the example, and `swift test` builds the Swift file. `cargo test --doc -p pigeon-client` passes (no doc tests).
- [x] Live: the Rust quickstart's sections, concatenated into `src/main.rs` of a fresh crate outside the workspace with the guide's `Cargo.toml` (a Git dependency pinned to a commit), ran against the harness relay. Pass: "Bob got "hello, Bob" from Ada", then "Ada saw it delivered". `QuickstartTests` passed under `scripts/e2e.sh --swift` (0.35 s) with the other SDK tests.
- [x] Perf: n/a

## C-16. The app routes through `pigeon_client::route`

- [x] Depends on: C-6, C-7
- [x] Edits: `pigeon-ffi/src/route.rs` exposes `route_outbound_item` and `pairwise_failure_disposition`. `pigeon-client` gains a default `runtime` feature, off in the app's build, so the app links `route` without tokio, rustls, or the vault. `PigeonCoreWire.relayAction()`, `welcomeFetch()`, invite envelopes, and `TransportMessageDisposition(pairwiseFailure:)` call them. The transports stay Swift
- [x] Builds: the first piece of the app on the shared crate
- [x] Result: no user-visible change in the app. Group relay items, Welcome fetches, invite envelopes, the refused 1:1 frame table, and 1:1 relay deposits with their nearby leg have one implementation. 1:1 routing moved in #255: `route_pairwise_items` (`pigeon-ffi/src/route_pairwise.rs`) wraps `pigeon_client::route::pairwise_deliveries`, which `PairwiseRelayTransport.deposits` and `PairwiseMeshBridge` call. Per the operator decision on #255, `pigeon-client` first took the app's rule: a 1:1 item whose core-chosen relay URL is unusable goes to the contact's card relays instead of staying pending. Pin tests (`PairwiseRelayRoutingTests`, `PairwiseMeshBridgeTests`) passed against the Swift router, then against the shared one
- [x] Unit: the existing `PigeonTests` and `PigeonFFITests` routing and protocol tests pass unchanged against the FFI router, plus pin tests written and passed against the Swift router first (`PigeonOutboundRoutingTests`, `GroupOutboundRoutingTests`) and `pigeon-ffi/src/route.rs` tests
- [x] Live: `scripts/live-relay-test.sh` passes its seven tests on a simulator
- [x] Perf: n/a (one FFI call per outbound item on a network-bound path)

## Operator decisions

Recorded 2026-12-04.

1. ADR 0006 is accepted. Build starts with C-1.
2. License: relicense the SDK path (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`,
   the new `pigeon-client`, and `proto/`) to MPL-2.0. `pigeon-relay` and
   `pigeon-cli` stay `AGPL-3.0-only`. The relicense lands as its own PR with an
   ADR that amends AGENTS.md's licensing policy, after the maintainer confirms
   ownership of every contribution (including commits made from a work
   address). Blocks C-15 only.
3. Open, lead's default: the CLI ships `--relay-ca`, so self-hosters with a
   private CA can use it and the harness can drive the `pigeon` binary.
4. Directory-vouched contacts message directly, without a request. The API and
   every host UI always show the trust level ("vouched by <host>" versus
   "verified in person"), and safety numbers stay available (C-14).
5. Open, lead's default: "relay cutover" means a user changing relays (C-12).
6. The E2E suite runs in the release workflows (the workflows that publish the
   relay image, the app, and versioned crates), not on every PR. It stays one
   local command (`scripts/e2e.sh`) for development. C-4's CI job is a release
   gate, not a PR check.
7. Open: whether the app's relay transport moves to the client after C-16.
   Decided later, on evidence about tokio under iOS background suspension.

## Unproven

- Whether Caddy and nginx end a no-shared-group handshake with an alert or an
  EOF. Both servers tried in the prototype sent EOF.
- The 369 ms and 196 ms prototype latencies are unexplained, and they come
  from debug builds on loopback.
- Resolved: a member whose session was down while its capability was
  replaced could not authenticate afterwards. A replaced capability now reads
  the coordinator log for a bounded time
  ([ADR 0009](../adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md)), and the scenarios no longer
  wait for every peer before each commit.
- Porting the Swift group relay reconcile rules to Rust without losing an edge
  case. C-8a lists each rule and its Rust home. The replacement registration
  on a new coordination id has unit tests only, since no scenario moves a
  group yet.
- UniFFI async with a tokio runtime inside an iOS app process: memory, and
  behavior under background suspension. Not on this plan's path. C-13 tests
  only on the macOS host.
- Swift simulator tests reading corpus files from the repository path. Inferred
  to work, since simulator processes see the host file system.
