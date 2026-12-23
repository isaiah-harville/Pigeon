# Pigeon relay

`pigeon-relay` is Pigeon's internet path: a zero-knowledge, federated
ciphertext relay. One deployment hosts pairwise mailboxes, authenticated opaque
group mailboxes, the signed MLS commit coordinator for groups, and encrypted
attachment blobs.

The relay stores and forwards opaque ciphertext addressed by a digest of the
recipient's public key. It cannot read messages. It holds no message keys, only
its own coordinator signing key. It keeps no accounts and logs no addresses or
content. Pigeon clients enforce confidentiality, authentication, integrity,
forward secrecy, and the safety-number check end to end. A compromised relay
learns metadata, such as who connects and when, and can drop or delay
ciphertext. It cannot read plaintext or forge a session.

[`SECURITY_MODEL.md`](../../docs/SECURITY_MODEL.md) §6.1 has the full threat model
and explains why remote delivery cannot be serverless.

## Run it

```sh
docker run -p 8080:8080 \
  -v pigeon-relay-state:/var/lib/pigeon-relay \
  -e PIGEON_COORDINATOR_MLDSA65_SEED_HEX="<64-hex-character-secret>" \
  ghcr.io/isaiah-harville/pigeon/relay:latest
```

The image is built for amd64 and arm64. It is distroless and runs as a non-root
user. The named volume keeps pairwise mailboxes and the group and coordinator
state. Run it on Kubernetes, Compose, or a VPS, and terminate TLS at your
ingress, because clients connect over `wss://`.

Release builds require the coordinator seed. Generate it from a
cryptographically secure source, such as `openssl rand -hex 32`, and keep it
the same across restarts. Store it in a secret manager. Never put it in an
image, a manifest, shell history, or logs.

### Configuration

The relay reads its configuration from environment variables. The
[configuration table](../../docs/host-a-relay.md#configuration) in the hosting
guide lists every variable with its default and limits.

The relay writes each pairwise envelope to SQLite (`mailboxes.sqlite3`) before
it replies `published`. That receipt lets the sender delete its own copy, so
while the recipient is offline or its phone is locked, the relay copy is often
the only one. The envelope survives a restart until the recipient acks it or it
expires. A reader that reconnects receives its whole backlog, paced by channel
backpressure, not only the first channel-full.

The relay also commits group registrations, opaque group entries, capability
cursors and tombstones, coordinator receipt chains, opaque invite envelopes,
group Welcome drops (`welcome_drops.sqlite3`), and attachment blobs
(`blobs.sqlite3`) to SQLite under
`PIGEON_RELAY_STATE_DIR` before it acknowledges them. Mount that directory on
persistent storage, and back it up together with the coordinator seed. Clients
authenticate the coordinator's ML-DSA-65 public key. Startup fails if the
configured seed does not match the key bound into the stored receipt logs.

Every key the relay checks is ML-DSA-65, with 1,952-byte keys, 3,309-byte
signatures, and an empty context. The relay rejects a 32-byte Ed25519 key as an
invalid registration. On its first start over the state of an Ed25519-era
relay, it deletes every row that an Ed25519 key bound, because no client can use
them again. That is group registrations, retirement records, coordinator logs,
and queued pairwise and invite envelopes. It logs one line of counts. If the old
`PIGEON_COORDINATOR_SIGNING_SEED_HEX` variable is set, startup stops with an
error that names it.

A registration does not expire. A group that is idle for
`PIGEON_GROUP_LEASE_SECS` gives up its active slot, and the relay keeps its
authorization on disk, used or not, until its owner dissolves it or an operator
removes it. A current member brings it back by authenticating. Expired
coordinator candidates stop counting against active-log capacity. Their signed
sequence and head stay on disk, so later receipts continue the same chain. A
dissolved or removed group leaves a small tombstone that binds the coordination
ID to its owner, so another key cannot claim that ID. Retained registrations,
tombstones, and coordinator heads are durable, and sustained registration abuse
makes them grow.

The relay allows at most eight registration attempts per WebSocket connection,
and 60 new groups per minute across the relay process. One source address may
register 60 groups at once, then one every two minutes. An identical retry for
an existing group does not count against the per-minute limit. The limit keeps
a burst from filling durable storage at once. An attacker who can keep sending
valid registrations and traffic can still take up capacity.

To reclaim an empty registration when the relay is at capacity, stop the relay
and run
`pigeon-relay reclaim-empty-group <state-dir> <coordination-id-hex>`. The
command refuses a group with queued ciphertext or retained coordinator
candidates. It keeps the coordinator receipt head, if there is one. Before you
run it, back up the state directory and the signing seed together. If the group
is empty but still in use, its clients must register it again, and delivery may
stop until they do. Check the group's history before you reclaim it.

### APNs push gateway

An APNs push to an app must be signed with that app's `.p8` key, so push
cannot be federated. For the Pigeon app, the official relay is the only one
that sets the `PIGEON_APNS_*` variables. An app that embeds the Pigeon SDK runs
its own relay with its own key, its bundle ID as `PIGEON_APNS_TOPIC`, and its
own `PIGEON_APNS_ALERT_TITLE` and `PIGEON_APNS_ALERT_BODY`. Without a key, the
relay refuses `register_push` and never pushes. With one, it sends a
content-free wake-up alert for each ordinary deposit, at most once every
`PIGEON_APNS_MIN_INTERVAL_SECS` for each mailbox or group reader. Deposits
inside that interval get one push when it ends, unless the mailbox is empty by
then. A `quiet` or `live` publish never pushes. The push payload carries no sender, content, or count. The
alert text is the same for every push.

The gateway keeps each registration on disk, so alerts keep working after a
restart: the mailbox address, the device token, and the day it was last
registered. Whoever gets the relay's disk can link a push token to a mailbox,
but reads no message. A registration is deleted when the client unregisters it,
when APNs reports the token dead, or after `PIGEON_APNS_TOKEN_TTL_DAYS` (90)
without renewal. A relay without a push gateway keeps none
([ADR 0019](../../docs/adr/0019-the-relay-keeps-push-registrations-on-disk.md)).
[SECURITY_MODEL.md](../../docs/SECURITY_MODEL.md) §6.1 covers the metadata this
exposes.

## Federation

Relays never talk to each other. Each user advertises the relays they read
from, and a sender deposits only on the recipient's relays. See
[Federation](../../docs/host-a-relay.md#federation) in the hosting guide.

## Protocol

Pairwise and invite traffic uses the WebSocket at `GET /ws`. Group messaging and
coordination use `GET /group/ws`. Both protocols use bounded JSON frames.
Attachment blobs use `GET /blob/ws`, with JSON control frames and binary blob
frames, and share the same connection and per-IP limits.
Connections share a global capacity limit. A connection that stays open must
authenticate within 60 seconds. The relay sees addresses, group coordination
IDs, capability IDs, cursors, sizes, timing, and client IPs. Message and MLS
candidate bodies stay opaque.

`GET /healthz` returns `ok`.

Every WebSocket must negotiate the relay protocol before any mailbox operation:

```json
{ "type": "hello", "min_protocol_version": 5, "max_protocol_version": 6 }
← { "type": "compatible", "protocol_version": 6, "relay_version": "0.8.0", "min_protocol_version": 5, "max_protocol_version": 6 }
```

The relay selects the highest version in both ranges. If the ranges do not
overlap, the relay sends an `incompatible` response with its minimum and
maximum. That connection cannot publish, subscribe, authenticate, or acknowledge
messages.

A mailbox address is 32 bytes, written as hex:
`SHA-256("pigeon/mailbox-address/v1" || ML-DSA-65 public key)`. To prove
ownership, a client presents the full public key and an ML-DSA-65 signature
over `"pigeon/mailbox-challenge/v1" || nonce`. The `nonce` is the 32 bytes of
the `challenge` frame. The relay checks that the key hashes to the address
before it checks the signature. The relay speaks protocol versions 5 and 6;
version 6 adds quiet and live publishes (below). Ed25519-era clients
(versions 2 and 3) and clients that sign the raw nonce (version 4) receive
`incompatible`.

Shareable invite inboxes use the same addresses. An anonymous sender sends
`invite_publish` with a pseudonymous mailbox address as `recipient`, opaque
`ciphertext`, and an optional `request_id`. The `published` receipt follows a
durable SQLite commit. A reader sends `invite_subscribe`, signs the normal
challenge with the inbox key, and sends `auth`. It receives retained and live
`envelope` frames, and deletes each one only with `ack`. Invite inboxes have
their own TTL, entry, byte, and deposit limits. The relay cannot read or
approve a group join. Invite inboxes do not accept APNs token registration or
trigger push wake-ups, so the relay never links a public invite address to a
device token. Join requests wait until an admin reconnects to the invite inbox.

**Deposit.** The sender needs no authentication, because it is anonymous to the
relay.

```json
{ "type": "publish", "recipient": "<hex mailbox address>", "ciphertext": "<base64>", "request_id": "<sender nonce>" }
→ { "type": "published", "id": "<id>", "request_id": "<sender nonce>" }
```

**Quiet and live publishes (protocol 6).** A `publish` may carry a `delivery`
([ADR 0014](../../docs/adr/0014-message-changes-and-presence-ride-in-mls.md)):

```json
{ "type": "publish", "recipient": "<hex>", "ciphertext": "<base64>", "request_id": "<id>", "delivery": "quiet" }
→ { "type": "published", "id": "<id>", "request_id": "<id>" }
{ "type": "publish", "recipient": "<hex>", "ciphertext": "<base64>", "request_id": "<id>", "delivery": "live" }
→ { "type": "published", "id": "<id>", "request_id": "<id>" }
← { "type": "signal", "ciphertext": "<base64>" }   // to each open protocol 6 subscriber
```

- `quiet` stores the entry like any other but sends no push wake-up. Clients
  use it for edits, deletes, and read receipts.
- `live` stores nothing and sends no push. The relay hands the ciphertext to
  the recipient's authenticated protocol 6 subscriptions as a `signal`, which
  has no id and is never acknowledged. A protocol 5 subscription gets nothing.
  The sender gets the same `published` reply whether or not anyone was
  subscribed, so the relay is not a presence oracle. Clients use it for typing
  indicators.
- Both have the same ciphertext limits as an ordinary publish. A connection may
  send 20 `live` publishes per 10 seconds; past that it gets
  `error { "message": "live publish rate exceeded" }`.
- On a protocol 5 connection, any `delivery` gets
  `error { "message": "delivery requires mailbox protocol 6" }`, and nothing is
  stored. An unknown `delivery` value is a malformed message.

When the mailbox or the relay has no room, the reply is
`{ "type": "error", "message": "relay at capacity", "request_id": "..." }`, and
nothing is stored. The sender keeps the message and retries; the relay never
drops mail it accepted to make room. Envelope ids are random and opaque.

**Read your mailbox.** The recipient must prove that it holds the mailbox key.

```json
{ "type": "subscribe", "mailbox": "<hex mailbox address>" }
← { "type": "challenge", "nonce": "<base64>" }
{ "type": "auth", "public_key": "<hex ML-DSA-65 public key>", "signature": "<base64 ML-DSA-65 signature over the nonce bytes>" }
← { "type": "ok", "detail": "authenticated" }
← { "type": "envelope", "id": "...", "ciphertext": "<base64>", "ts": 1718500000 }
   …(queued, then live as they arrive)…
{ "type": "ack", "id": "<id>" }     // deletes the envelope
```

Two connections may read one mailbox at once. A third replaces the oldest,
which the relay closes. The relay also closes a reader that sends nothing, not
even a WebSocket ping, for `PIGEON_RELAY_MAILBOX_IDLE_SECS`. Every endpoint
holds only a bounded number of unread reply bytes and reads no further request
until the client catches up (see Sizing in
[Operating notes](../../docs/host-a-relay.md#operating-notes)).

**Push wake-up.** The recipient sends these after `auth`, on the official relay
only.

```json
{ "type": "register_push", "token": "<hex APNs device token>" }
← { "type": "ok", "detail": "push registered" }
{ "type": "unregister_push", "token": "<hex APNs device token>" }  // push turned off, or a new token
← { "type": "ok", "detail": "push unregistered" }
```

The relay honors these only on an authenticated connection, so only the
mailbox's key holder can bind a token to it. It also needs a configured APNs
gateway. Otherwise the relay replies
`{ "type": "error", "message": "push not supported" }`.

Because of the challenge, the relay only ever learns public keys, and only the
holder of a mailbox's private key can drain it. A depositor needs only the
address. The relay sees the public key when its owner subscribes. Delivery is
at least once, and the recipient's messaging core drops duplicates.

Group connections negotiate protocol version 9 or 10 separately, and the
relay chooses the highest both speak. They authenticate a
group-scoped capability challenge with an ML-DSA-65 signature. Capability and
controller keys are hex ML-DSA-65 public keys. Registration and coordinator
signatures are base64. A group frame holds one item of up to 4.25 MiB, which is
a 4 MiB MLS object plus its envelope. Encoded as base64, a frame reaches about
5.7 MiB (6,007,468 bytes). A group socket accepts frames that large only after
it authenticates as a capability. Before that, its limit is about 521 KiB,
enough for a `register` that carries 128 capability keys. Mailbox and invite
sockets accept about 257 KiB, which is one largest ciphertext plus its
envelope. A larger frame closes the connection.

A canonical registration replaces the complete capability set in one step. That
revokes removed members without exposing the roster's root identities. The
coordinator orders opaque candidates and signs an append-only receipt chain.
Clients still validate every MLS commit and policy change end to end. The
relay cannot decrypt, authorize, or forge a group change. It can see
group-level metadata, and it can delay or block progress. Each capability may
submit at most `PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH` candidates per
epoch, so one member cannot use up the epoch's shared candidate budget.

A new anonymous registration receives a 32-byte base64
`registration_challenge` with a difficulty in bits. Within 60 seconds, the
client returns a base64 eight-byte `admission_solution` on the same signed
`register` frame. The work input is the SHA-256 of the admission domain, the
challenge nonce, the SHA-256 of the canonical registration transcript, and the
solution bytes. A relay may reject a registration or reactivation with
`error { "message": "capacity" }`, and the client can retry later. A group
whose lease ends keeps its capability keys, authorization generation, cursors,
and next sequence on disk. A current member can reactivate it by completing the
normal capability challenge. Retained authorization uses disk, so set a disk
budget and a maintenance policy. Proof of work raises the cost of mass
registration, but it does not stop a well-funded attacker.

When the owner dissolves a group, the owner's controller sends `revoke_group`
after the final commit is appended. The relay then installs a draining
tombstone. Appends, coordinator submissions, and capability changes fail at
once. Existing readers can still authenticate, fetch the final ciphertext and
the signed coordinator log, and advance their cursors. The relay deletes the
group and its entries one `PIGEON_GROUP_TTL_SECS` after dissolution. A member
that stays offline longer than that never receives the dissolution commit. It
sees only a relay that no longer recognizes the group.

On the official deployment, the relay wakes group readers that have a
registered push token for new group entries other than `quiet` appends, new
coordinator receipts, and dissolution.

### Quiet appends and signals (protocol 10)

```json
{ "type": "hello", "min_protocol_version": 9, "max_protocol_version": 10 }
← { "type": "compatible", "protocol_version": 10, "relay_version": "0.8.0" }
{ "type": "append", "ciphertext": "<base64>", "quiet": true }
← { "type": "appended", "sequence": 42 }
{ "type": "signal", "ciphertext": "<base64>" }
← { "type": "ok" }
← { "type": "signal", "ciphertext": "<base64>" }   // on the group's other protocol 10 sessions
```

- `quiet: true` stores the entry and wakes open readers with `wake`, but sends
  no push.
- `signal` needs an authenticated capability that can append. The relay hands
  the ciphertext to the group's other open, read-capable, protocol 10
  sessions. It never stores, pushes, or logs it, and the sender always gets
  `ok`, whoever is connected. It has the same size limit as `append`. A
  connection may send 20 signals per 10 seconds; past that it gets
  `error { "message": "signal rate exceeded" }`.
- On a protocol 9 connection, `quiet` (even `false`) and `signal` get
  `error { "message": "quiet and signal require group relay protocol 10" }`.

### Welcome drops

Once a group has about a dozen members, an MLS Welcome is too large for a
mailbox entry. An admin deposits the Welcome once on the group relay under a
random 32-byte locator, and each joiner fetches it by that locator
([ADR 0005](../../docs/adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).

```json
{ "type": "deposit_welcome", "locator": "<64 hex>", "welcome": "<base64>", "readers": 3 }
← { "type": "welcome_deposited", "locator": "<64 hex>" }
{ "type": "fetch_welcome", "locator": "<64 hex>" }
← { "type": "welcome_drop", "locator": "<64 hex>", "welcome": "<base64>" }
← { "type": "welcome_missing", "locator": "<64 hex>" }
```

`deposit_welcome` needs an authenticated capability that can append, and a
`readers` value from 1 to 128. The relay replies only after it commits the
drop. If a client resends the same locator with the same bytes for the same
group, the relay replies `welcome_deposited` again and changes nothing.
Different bytes or a different group get `error`. When the per-group or
relay-wide budget is full, the relay replies `error { "message": "capacity" }`
and never evicts another drop.

`fetch_welcome` needs no authentication, because the joiner is not a member
yet. The locator is the authorization. Each drop allows three fetches per
reader. The relay deletes it after the last fetch or when
`PIGEON_WELCOME_DROP_TTL_SECS` passes. An unknown, expired, or used-up locator
gets `welcome_missing`. A connection may send at most four `fetch_welcome`
messages.

### Attachment blobs

`GET /blob/ws` carries encrypted attachment chunks (blob protocol 1,
[design](../../docs/design/attachments.md)). Text frames are JSON of at most
16 KiB. A blob travels in the binary frame right after its `put_mailbox`,
`put_group`, or `blob` frame, at most 1,048,592 bytes.

```json
{ "type": "hello", "min_protocol_version": 1, "max_protocol_version": 1 }
{ "type": "put_mailbox", "locator": "<64 hex>", "recipient": "<64 hex>", "size": 1048592 }
{ "type": "put_group", "locator": "<64 hex>", "coordination_id": "<64 hex>", "capability_id": "<64 hex>", "readers": 3, "signature": "<base64>", "size": 1048592 }
← { "type": "stored", "locator": "<64 hex>" }
{ "type": "get", "locator": "<64 hex>" }
← { "type": "blob", "locator": "<64 hex>", "size": 1048592 }
← { "type": "missing", "locator": "<64 hex>" }
← { "type": "error", "locator": "<64 hex>", "reason": "rejected" }
```

The locator is `SHA-256("pigeon/attachment-blob/v1" || blob)`; a blob that is
empty, too large, a different length from `size`, or hashes elsewhere is
`rejected`. `put_mailbox` needs no authentication and counts
as 15 readers, the most devices two people can list without the one that uploads.
`put_group` carries an ML-DSA-65 signature (empty context) by a current
appending capability over `"pigeon/blob-put/v1" || coordination_id ||
capability_id || locator || u32be(readers)`, else `unauthorized`; `readers`
is 1 to 128. Storing a stored locator replies `stored` and charges nothing.
Each `get` spends a fetch, and a blob is deleted after three fetches per reader
or at `PIGEON_RELAY_BLOB_TTL_SECS`. A full scope or relay answers `at_capacity`.
A frame the relay cannot parse, a request before `hello`, a binary frame with
no put before it, or a text frame where a blob belongs gets
`error { "reason": "protocol" }`; every text frame and every stray binary
frame gets exactly one reply, in order. A frame over its limit closes the
connection.

## Develop

```sh
cargo run            # listens on 0.0.0.0:8080
cargo clippy --all-targets -- -D warnings
xfmt --check .
```

CI (`.github/workflows/rust.yml`) runs clippy and the tests on every pull
request, and `.github/workflows/xfmt.yml` checks the format. On `main`,
`.github/workflows/relay.yml` runs the relay's tests and the end-to-end suite.
Only if both pass does it build the multi-arch image and push it to GHCR. Every
such merge publishes `latest`. A merge that changes the version in `Cargo.toml`
also publishes the matching tag, such as `v0.6.0`. Git tags do not trigger a
release.

## Roadmap

The main open work is metadata minimization, tracked as audit items 14, 15,
and 16 in [SECURITY_REVIEW.md](../../docs/SECURITY_REVIEW.md). This relay is not
audited.

## License

Licensed under the GNU Affero General Public License v3.0 only
(`AGPL-3.0-only`). See [LICENSE](LICENSE). The AGPL is deliberate for a network
service. If you run a modified relay, §13 requires you to offer its source to
the users who interact with it over the network.
