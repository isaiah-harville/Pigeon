# Pigeon Relay

A **zero-knowledge, federated ciphertext relay**: Pigeon's internet path. One deployment hosts pairwise mailboxes, authenticated opaque group
mailboxes, and the group's signed MLS commit coordinator.

It stores and forwards opaque ciphertext addressed by a digest of a
recipient's public key. It **cannot read messages**, holds no message keys (only its own
coordinator signing key), keeps no accounts, and logs no
addresses or content. Pigeon clients enforce confidentiality, authentication,
integrity, forward secrecy, and the safety-number check end to end. A
compromised relay learns metadata, such as who connects and when, and can drop
or delay ciphertext. It cannot read plaintext or forge a session.

See [`SECURITY_MODEL.md`](../docs/SECURITY_MODEL.md) §6.1 for the full
threat model and why remote delivery cannot be serverless.

## Run it

```sh
docker run -p 8080:8080 \
  -v pigeon-relay-state:/var/lib/pigeon-relay \
  -e PIGEON_COORDINATOR_MLDSA65_SEED_HEX="<64-hex-character-secret>" \
  ghcr.io/isaiah-harville/pigeon/relay:latest
```

The image is multi-arch (amd64/arm64), distroless, and non-root. The named
volume preserves pairwise mailboxes and group/coordinator state. Point your
homelab Kubernetes / Compose / VPS at it and terminate TLS at your ingress
(clients use `wss://`). The coordinator seed is required in release builds, must
be generated from a cryptographically secure source, and must remain stable
across restarts. Store it in a secret manager; never put it in an image,
manifest, shell history, or logs.

### Configuration

The relay is configured with environment variables. The complete list, with
defaults and limits, is in the
[configuration table](../docs/host-a-relay.md#configuration) of the hosting
guide.

Pairwise mailboxes are written through to SQLite (`mailboxes.sqlite3`) before
the relay replies `published`. That receipt lets the sender retire its copy, so
the relay copy is often the only one while the recipient is offline or its phone
is locked; it survives a restart until the recipient acks it or it expires. A
reconnecting reader receives its whole backlog under channel backpressure, not
just the first channel-full. Group registrations, opaque group entries, capability
cursors/tombstones, coordinator receipt chains, opaque invite envelopes, and group Welcome drops (`welcome_drops.sqlite3`) are committed to SQLite under
`PIGEON_RELAY_STATE_DIR` before the relay acknowledges them. Mount that directory
on persistent storage and back it up together with the coordinator seed. Clients
authenticate the coordinator's ML-DSA-65 public key, and startup fails if the
configured seed does not match the key bound into the stored receipt logs.

Every key the relay checks is ML-DSA-65 (1,952-byte keys, 3,309-byte
signatures, empty context). A 32-byte Ed25519 key is rejected as an invalid
registration. On first start over the state of an Ed25519-era relay, the relay
deletes every row an Ed25519 key bound (group registrations, retirement records,
coordinator logs, and queued pairwise and invite envelopes), because no client
can use them again, and logs one line of counts. The old
`PIGEON_COORDINATOR_SIGNING_SEED_HEX` variable stops startup with an error that
names it.

An unused registration expires after one group TTL if it has never stored a
group entry, submitted a coordinator candidate, or changed authorization. Groups that have carried traffic retain
authorization until owner dissolution or operator action. Expired coordinator
candidates stop consuming active-log capacity; their signed sequence and head
remain on disk so later receipts continue the same chain.
Expired registrations leave a compact owner-binding tombstone, so another key
cannot claim the same coordination ID. These tombstones and coordinator heads
remain durable and can grow with sustained registration abuse.

Admission allows at most eight registration attempts per WebSocket connection
and 60 new groups per minute across the relay process. Identical retries for an
existing group do not consume the global budget. The limit keeps bursts from
immediately filling durable storage; an attacker who can sustain valid
registrations and traffic can still occupy capacity.

To reclaim an empty registration at capacity, stop the relay and run
`pigeon-relay reclaim-empty-group <state-dir> <coordination-id-hex>`. The command
refuses a group with queued ciphertext or retained coordinator candidates. It
keeps the coordinator receipt head, if any. Back up the state directory and
the signing seed together before maintenance. Reclaiming an empty but still
used group makes its clients re-register and may interrupt delivery; inspect
the group lifecycle before using this operator command.

### APNs push gateway (official deployment only)

An APNs push to the Pigeon bundle ID can only be signed by the holder of the
app's `.p8` key, so push cannot be federated. Only the official relay sets the
`PIGEON_APNS_*` variables. Without them the relay refuses `register_push` and
never pushes. With them it sends a content-free wake-up alert on deposit. The
gateway keeps only device tokens in memory, and the push payload carries no
sender, content, or count. See
[SECURITY_MODEL.md §6.1](../docs/SECURITY_MODEL.md) for the metadata tradeoff.

## Federation

Relays never talk to each other. Each user advertises the relays they read
from, and a sender deposits only on the recipient's relays. See
[Host a Relay](../docs/host-a-relay.md#federation).

## Protocol

Pairwise and invite WebSocket traffic uses `GET /ws`; group messaging and coordination use
`GET /group/ws`. Both protocols use bounded JSON frames. Connections share a
global capacity limit and must authenticate within 60 seconds if they remain open.
Addresses, group
coordination IDs, capability IDs, cursors, sizes, timing, and client IPs are
relay-visible metadata. Message and MLS candidate bodies remain opaque.

Health: `GET /healthz` → `ok`.

Every WebSocket must negotiate the relay protocol before any mailbox operation:

```json
{ "type": "hello", "min_protocol_version": 5, "max_protocol_version": 5 }
← { "type": "compatible", "protocol_version": 5, "relay_version": "0.6.0", "min_protocol_version": 5, "max_protocol_version": 5 }
```

The relay selects the highest overlapping version. A disjoint range receives an
`incompatible` response containing the relay's minimum and maximum, and the
connection cannot publish, subscribe, authenticate, or acknowledge messages.

A mailbox address is 32 bytes, written as hex:
`SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`. Ownership is
proved by presenting the full public key with an ML-DSA-65 signature over
`"pigeon/mailbox-challenge/v1" || nonce`, where `nonce` is the 32 bytes of the
`challenge` frame; the relay checks that the key hashes to the address before
it checks the signature. Protocol version 5 is the only version: Ed25519-era
clients (versions 2 and 3) and clients that sign the raw nonce (version 4)
receive `incompatible`.

Shareable invite inboxes use the same addresses. An anonymous sender
uses `invite_publish` with a pseudonymous mailbox address as `recipient`, opaque
`ciphertext`, and optional `request_id`; a `published` receipt follows a durable
SQLite commit. A reader uses `invite_subscribe`, then signs the normal challenge
with that inbox key and sends `auth`. It receives retained and live `envelope`
frames and deletes each only with `ack`. These inboxes have separate TTL, entry,
byte, and deposit limits; the relay cannot read or approve a group join. Invite
inboxes do not accept APNs token registration or trigger push wake-ups, avoiding
a relay-side link from a public invite address to a device token. Join requests
wait until an admin reconnects to the invite inbox.

**Deposit (sender, no auth, because the sender is anonymous to the relay):**

```json
{ "type": "publish", "recipient": "<hex mailbox address>", "ciphertext": "<base64>", "request_id": "<sender nonce>" }
→ { "type": "published", "id": "<id>", "request_id": "<sender nonce>" }
```

**Read your mailbox (recipient, must prove key ownership):**

```json
{ "type": "subscribe", "mailbox": "<hex mailbox address>" }
← { "type": "challenge", "nonce": "<base64>" }
{ "type": "auth", "public_key": "<hex ML-DSA-65 public key>", "signature": "<base64 ML-DSA-65 signature over the nonce bytes>" }
← { "type": "ok", "detail": "authenticated" }
← { "type": "envelope", "id": "...", "ciphertext": "<base64>", "ts": 1718500000 }
   …(queued, then live as they arrive)…
{ "type": "ack", "id": "<id>" }     // deletes the envelope
```

**Push wake-up (recipient, after auth; official relay only):**

```json
{ "type": "register_push", "token": "<hex APNs device token>" }
← { "type": "ok", "detail": "push registered" }
{ "type": "unregister_push", "token": "<hex APNs device token>" }  // opt-out / rotation
← { "type": "ok", "detail": "push unregistered" }
```

Only honored on an **authenticated** connection (so a token is bound to a mailbox
solely by that mailbox's key holder) and only when an APNs gateway is configured;
otherwise the relay replies `{ "type": "error", "message": "push not supported" }`.

The challenge–response means the relay only ever learns *public* keys, and only
the holder of a mailbox's private key can drain it. A depositor needs only the
address; the relay sees the public key when its owner subscribes. Delivery is at-least-once; the recipient's messaging core drops duplicates.

Group connections separately negotiate protocol version 9 and authenticate a
group-scoped capability challenge with an ML-DSA-65 signature. Capability and
controller keys are hex ML-DSA-65 public keys; registration and coordinator
signatures are base64. A group frame holds one item of up to 4.25 MiB (a 4 MiB
MLS object plus its envelope), base64-encoded, so frames reach about 5.7 MiB (6,007,468 bytes).
A group socket accepts frames that large only after it authenticates as a
capability. Before that its limit is about 521 KiB, enough for a `register`
carrying 128 capability keys. Mailbox and invite sockets accept about 257 KiB,
one largest ciphertext plus its envelope. A larger frame closes the connection.
A canonical registration atomically replaces
the complete capability set, which revokes removed members without exposing the
roster's root identities. The coordinator orders opaque candidates and signs an
append-only receipt chain; clients still validate every MLS commit and policy
transition end to end. The service cannot decrypt, authorize, or forge a group
transition, but it can observe group-level metadata and can delay or deny
progress. Each capability may submit at most
`PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH` candidates per epoch, so one
member cannot exhaust the epoch's shared candidate budget.

New anonymous registrations receive a 32-byte base64 `registration_challenge`
with a difficulty in bits. The client returns a base64 eight-byte
`admission_solution` on the same signed `register` frame within 60 seconds.
The work input is SHA-256 of the admission domain, challenge nonce, SHA-256 of
the canonical registration transcript, and solution bytes. A relay may reject
registration or reactivation with `error { "message": "capacity" }`; clients
can retry later. A group whose lease ends retains its capability keys,
authorization generation, cursors, and next sequence on disk. A current member
can reactivate it by completing the normal capability challenge. Historical
authorization consumes disk; operators must set a disk budget and maintenance
policy. Proof of work raises the cost of mass registration but does not stop a
well-funded attacker.

When the owner dissolves a group, the owner's controller sends `revoke_group`
after the terminal commit is appended. The relay then installs a draining
tombstone: appends, coordinator submissions, and capability changes fail closed
immediately, while existing readers can still authenticate, fetch the terminal
ciphertext and the signed coordinator log, and advance their cursors. The group
and its entries are deleted one `PIGEON_GROUP_TTL_SECS` after dissolution. A
member offline for longer than that never receives the dissolution commit and
sees only a relay that no longer recognizes the group.

On the official deployment, group readers with a registered push token are woken
for new mailbox entries, new coordinator receipts, and dissolution.

**Welcome drops.** An MLS Welcome is too large for a mailbox
entry once a group has a dozen members, so an admin deposits it once on the
group relay under a random 32-byte locator, and each joiner fetches it by
locator ([ADR 0005](../docs/adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).

```json
{ "type": "deposit_welcome", "locator": "<64 hex>", "welcome": "<base64>", "readers": 3 }
← { "type": "welcome_deposited", "locator": "<64 hex>" }
{ "type": "fetch_welcome", "locator": "<64 hex>" }
← { "type": "welcome_drop", "locator": "<64 hex>", "welcome": "<base64>" }
← { "type": "welcome_missing", "locator": "<64 hex>" }
```

`deposit_welcome` needs an authenticated capability that can append, and
`readers` from 1 to 128. The relay replies only after the drop is committed.
Resending the same locator with the same bytes for the same group replies
`welcome_deposited` again and changes nothing; different bytes or a different
group get `error`. A full per-group or relay-wide budget gets
`error { "message": "capacity" }` and never evicts another drop.
`fetch_welcome` needs no authentication: the joiner is not a member yet, and
the locator is the authorization. Each drop allows three fetches per reader and
is deleted after the last one or when `PIGEON_WELCOME_DROP_TTL_SECS` passes. An
unknown, expired, or used-up locator gets `welcome_missing`. A connection may
send at most four `fetch_welcome` messages.

## Develop

```sh
cargo run            # listens on 0.0.0.0:8080
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

CI (`.github/workflows/relay.yml`) runs fmt, clippy, and the tests on every
pull request. On `main` it also runs the end-to-end suite, and only if that
passes builds and pushes the multi-arch image to GHCR. Every such merge
publishes `latest`; a merge that changes the version in `Cargo.toml` also
publishes the matching tag, such as `v0.6.0`. Git tags do not trigger a
release.

## Roadmap

Metadata minimization is the main open work. It is tracked as audit items
14–16 in [SECURITY_REVIEW.md](../docs/SECURITY_REVIEW.md). This relay is not
audited.

## License

Licensed under the **GNU Affero General Public License v3.0 only**
(`AGPL-3.0-only`). See [LICENSE](LICENSE). The AGPL is deliberate for a network
service: if you run a modified relay, §13 requires you to offer its source to the
users interacting with it over the network.
