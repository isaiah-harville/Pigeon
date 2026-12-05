# Host a Relay

A Pigeon relay is a **blind ciphertext mailbox**. It stores and forwards opaque
blobs addressed by a digest of a recipient's public key so people can reach each other when
they are out of Bluetooth/local range and on different networks.

A relay **cannot read your messages**. It holds no message keys, keeps no
accounts, and never sees plaintext. The only key it holds is its own group
coordinator signing key. Pigeon clients enforce confidentiality, authentication,
forward secrecy, and the safety-number check end to end. Relays are federated,
so you can run your own instead of depending on someone else's server.

!!! warning "Not audited"
    Pigeon is pre-release and has not been independently audited. A relay
    operator can see connection metadata (which keys connect, when, and roughly
    how much traffic) and can drop or delay ciphertext, but cannot read it.

## What you need

- A machine reachable from the internet, such as a small VPS, a homelab box
  behind a tunnel, or a Kubernetes cluster.
- Docker (or any OCI runtime).
- A domain name and TLS. Pigeon clients connect over `wss://`, so you need a
  certificate; terminate TLS at a reverse proxy in front of the relay.

Pairwise envelopes, group registrations, opaque group ciphertext, capability
state, dissolution tombstones, and coordinator receipt chains are committed to
SQLite before they are acknowledged, so a restart keeps every message still
waiting for its recipient. Mount the relay state directory on persistent storage and keep
the stable coordinator signing seed in a separate secret manager.

## 1. Run the container

!!! note "Upgrading a relay that used Ed25519"
    Relays from before the post-quantum release used Ed25519 keys. On its first
    start, the new relay deletes everything an Ed25519 key bound: group
    registrations and retirement records, coordinator receipt logs, and queued
    pairwise and invite envelopes. None of it is usable after the change: no
    client can prove ownership of an Ed25519 address or verify an Ed25519
    receipt again. The relay logs one line with the number of rows it removed,
    and never logs keys or addresses. Back up the state directory first if you
    want to keep a copy. Replace `PIGEON_COORDINATOR_SIGNING_SEED_HEX` with a
    new `PIGEON_COORDINATOR_MLDSA65_SEED_HEX`; the relay refuses to start while
    the old variable is set. Clients must update before they can use the relay
    again.

```sh
openssl rand -hex 32 # store this in your secret manager
docker run -d --name pigeon-relay \
  --restart unless-stopped \
  -p 127.0.0.1:8080:8080 \
  -v pigeon-relay-state:/var/lib/pigeon-relay \
  -e PIGEON_COORDINATOR_MLDSA65_SEED_HEX='<stored 64-character hex seed>' \
  -e PIGEON_TRUSTED_PROXY_IP='<proxy IP seen by the container>' \
  ghcr.io/isaiah-harville/pigeon/relay:latest
```

That is the whole deployment. The image is multi-arch (amd64/arm64),
distroless, and runs as a non-root user with no shell.

Binding to `127.0.0.1` keeps the plain-HTTP port private; your reverse proxy is
the only thing that talks to it. Check it is alive:

```sh
curl http://127.0.0.1:8080/healthz   # -> ok
```

### Docker Compose

```yaml
services:
  relay:
    image: ghcr.io/isaiah-harville/pigeon/relay:latest
    restart: unless-stopped
    ports:
      - "127.0.0.1:8080:8080"
    volumes:
      - pigeon-relay-state:/var/lib/pigeon-relay
    environment:
      PIGEON_RELAY_TTL_SECS: "2592000"
      PIGEON_RELAY_MAX_QUEUE: "1000"
      PIGEON_COORDINATOR_MLDSA65_SEED_HEX: "${PIGEON_COORDINATOR_MLDSA65_SEED_HEX}"

volumes:
  pigeon-relay-state:
```

### Configuration

The relay reads its configuration from environment variables at startup. Every
numeric value must be a positive integer, and the relay refuses to start and
names the variable when a value is invalid.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PIGEON_RELAY_ADDR` | `0.0.0.0:8080` | Listen address inside the container. |
| `PIGEON_RELAY_STATE_DIR` | `/var/lib/pigeon-relay` | Directory for the SQLite databases that hold mailboxes, groups, coordinator logs, invite inboxes, and welcome drops (`welcome_drops.sqlite3`). |
| `PIGEON_RELAY_MAX_CONNECTIONS` | `1024` | Maximum concurrent WebSocket connections across `/ws` and `/group/ws`. |
| `PIGEON_RELAY_MAX_INBOUND_BYTES` | `268435456` (256 MiB) | Relay-wide ceiling on partly received messages that authenticated `/group/ws` connections hold beyond each connection's own 521 KiB. At least one group frame (6007468 bytes). See Sizing under [Operating notes](#operating-notes). |
| `PIGEON_TRUSTED_PROXY_IP` | unset | IP address of the reverse proxy whose `X-Real-IP` header the relay trusts for per-IP limits. See [Operating notes](#operating-notes). |
| `PIGEON_RELAY_TTL_SECS` | `2592000` (30 days) | How long an undelivered pairwise envelope is kept. |
| `PIGEON_RELAY_MAX_QUEUE` | `1000` | Maximum envelopes kept per pairwise mailbox. |
| `PIGEON_RELAY_MAX_MAILBOXES` | `10000` | Maximum pairwise mailboxes held at once. |
| `PIGEON_RELAY_MAX_TOTAL_BYTES` | `536870912` (512 MiB) | Hard ceiling on stored pairwise ciphertext. |
| `PIGEON_GROUP_TTL_SECS` | `2592000` (30 days) | Lifetime of group ciphertext, and the read grace period after a group is dissolved. |
| `PIGEON_GROUP_REPLACED_CAPABILITY_TTL_SECS` | value of `PIGEON_GROUP_TTL_SECS` | How long a member capability that a membership change replaced can still read the group's coordinator log, and nothing else, so a member that was offline can learn its new capability. It also ends after 16 later replacements. |
| `PIGEON_GROUP_LEASE_SECS` | `2592000` (30 days) | Idle time before a group leaves active capacity. Its authorization and unexpired entries stay on disk. |
| `PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS` | `18` | Leading zero bits of SHA-256 proof of work required to register a new group, from 1 to 28. Benchmark on supported phones before you raise it. |
| `PIGEON_GROUP_MAX_GROUPS` | `10000` | Maximum active groups. Inactive authorization stays on disk. |
| `PIGEON_GROUP_MAX_CAPABILITIES` | `128` | Maximum member capabilities per group. At most 128. |
| `PIGEON_GROUP_MAX_ENTRY_BYTES` | `4456448` (4.25 MiB) | Maximum opaque group entry: one 4 MiB MLS object plus its envelope. At most the default. |
| `PIGEON_GROUP_MAX_ENTRIES` | `10000` | Maximum entries kept per group. |
| `PIGEON_GROUP_MAX_TOTAL_BYTES` | `536870912` (512 MiB) | Hard ceiling on group ciphertext. |
| `PIGEON_GROUP_MAX_FETCH_BYTES` | `4194304` (4 MiB) | Maximum group fetch response. |
| `PIGEON_INVITE_TTL_SECS` | `604800` (7 days) | How long opaque invite requests and replies are kept. At most one year. |
| `PIGEON_INVITE_MAX_MAILBOXES` | `10000` | Maximum invite inboxes holding ciphertext. |
| `PIGEON_INVITE_MAX_ENTRIES` | `128` | Maximum envelopes kept per invite inbox. At most 128. |
| `PIGEON_INVITE_MAX_ENTRY_BYTES` | `87384` (about 85 KiB) | Maximum invite envelope, counted as the base64 text clients publish. The default admits the largest envelope a client accepts (64 KiB); a joiner's post-quantum join material is about 64 KB as base64, so a lower value breaks invite joins. At most 256 KiB. |
| `PIGEON_INVITE_MAX_TOTAL_BYTES` | `67108864` (64 MiB) | Hard ceiling on invite ciphertext. |
| `PIGEON_INVITE_MAX_DEPOSITS_PER_MINUTE` | `120` | Deposit limit that applies to each invite inbox and to the whole relay. |
| `PIGEON_WELCOME_DROP_TTL_SECS` | `604800` (7 days) | How long a group Welcome waits on the relay for its joiners. A joiner who comes online later must be invited again. At most one year. |
| `PIGEON_WELCOME_DROP_MAX_BYTES` | `4456448` (4.25 MiB) | Maximum Welcome in one drop. At most the default, which fits the Welcome of a full 128-member group. |
| `PIGEON_WELCOME_DROP_MAX_PER_GROUP` | `32` | Maximum unexpired drops one group holds at once. |
| `PIGEON_WELCOME_DROP_MAX_GROUP_BYTES` | `33554432` (32 MiB) | Maximum Welcome bytes one group holds at once. At least `PIGEON_WELCOME_DROP_MAX_BYTES`. |
| `PIGEON_WELCOME_DROP_MAX_TOTAL_BYTES` | `1073741824` (1 GiB) | Hard ceiling on stored Welcome drops. At least `PIGEON_WELCOME_DROP_MAX_GROUP_BYTES`. |
| `PIGEON_COORDINATOR_MAX_PER_EPOCH` | `256` | Candidate commits kept per group epoch. |
| `PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH` | `8` | Candidate commits kept per member capability per epoch. At most `PIGEON_COORDINATOR_MAX_PER_EPOCH`. |
| `PIGEON_COORDINATOR_MAX_LOGS` | value of `PIGEON_GROUP_MAX_GROUPS` | Maximum group logs holding candidates. Receipt heads stay on disk. |
| `PIGEON_COORDINATOR_MAX_CANDIDATES_PER_LOG` | `10000` | Maximum candidates kept per group log. |
| `PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES` | `4456448` (4.25 MiB) | Maximum opaque MLS candidate: one 4 MiB MLS object plus its envelope. At most the default. |
| `PIGEON_COORDINATOR_MAX_TOTAL_BYTES` | `268435456` (256 MiB) | Hard ceiling on stored candidates. |
| `PIGEON_COORDINATOR_MAX_FETCH_BYTES` | `4194304` (4 MiB) | Maximum coordinator fetch response. |
| `PIGEON_COORDINATOR_TTL_SECS` | `2592000` (30 days) | How long a candidate is kept. |
| `PIGEON_COORDINATOR_MLDSA65_SEED_HEX` | required in release builds | Stable 32-byte ML-DSA-65 seed (FIPS 204 `ξ`) as 64 hex characters, from `openssl rand -hex 32`. A debug build without it uses a random seed. |
| `PIGEON_COORDINATOR_SIGNING_SEED_HEX` | must be unset | The old Ed25519 seed. The relay refuses to start while it is set; remove it and never reuse its value as the ML-DSA-65 seed. |

A per-item size limit must not exceed its total-byte ceiling, and a fetch limit
must not exceed its ceiling either.

The official relay also runs an APNs push gateway. A self-hosted relay leaves
these unset and never sends pushes. The gateway starts only when the team ID,
key ID, topic, and one of the two key variables are all set; a partial set
names the missing variables at startup.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PIGEON_APNS_TEAM_ID` | unset | Apple Developer team ID (JWT `iss`). |
| `PIGEON_APNS_KEY_ID` | unset | APNs auth key ID (JWT `kid`). |
| `PIGEON_APNS_TOPIC` | unset | App bundle ID, used as the APNs topic. |
| `PIGEON_APNS_KEY_PEM` | unset | The `.p8` auth key as inline PEM. Takes precedence over `PIGEON_APNS_KEY_PATH`. |
| `PIGEON_APNS_KEY_PATH` | unset | Path to the `.p8` auth key file. |
| `PIGEON_APNS_HOST` | `api.push.apple.com` | APNs host. Use `api.sandbox.push.apple.com` for development builds. |
| `PIGEON_APNS_MIN_INTERVAL_SECS` | `30` | Minimum gap between pushes to one mailbox. |

The `.p8` key is a secret. Mount it read-only and keep it out of images and
logs.

Lower ciphertext TTLs and queue sizes trade deliverability for retention. An
inactive lease releases an active slot but keeps authorization generation,
capabilities, cursors, sequence, and coordinator receipt history. Current members
can reactivate when capacity is available. Budget disk for that retained state;
the active-group limit is not a disk limit. Keep group and coordinator TTLs aligned
for terminal MLS commit delivery. Never
rotate the coordinator seed for an existing deployment: clients authenticate
that key as part of group policy, so rotation requires explicit in-app recovery.

`PIGEON_RELAY_MAX_MAILBOXES` and `PIGEON_RELAY_MAX_TOTAL_BYTES` are the pairwise
capacity ceiling. They matter because **anyone can deposit**. A sender is
anonymous to the relay, so there is no account to rate limit. Past the mailbox
limit, a deposit addressed to a *new* mailbox is refused and existing mailboxes
keep working. Past the byte limit, each deposit evicts the oldest envelope from
whichever mailbox is holding the most, so a flooding address pays for its own
pressure rather than evicting everyone else's mail.

## 2. Terminate TLS

Clients require `wss://`, so the proxy must upgrade WebSocket connections and
serve a valid certificate. Point it at `http://127.0.0.1:8080`.

The proxy must also negotiate the post-quantum TLS key exchange
`X25519MLKEM768` (TLS 1.3). The terminal client offers no other group, so a
proxy without it fails every terminal client handshake with
`relay <host> does not offer post-quantum TLS (X25519MLKEM768)`. The iOS app
uses the system TLS stack, which also offers classical groups, so without the
hybrid group its relay connections fall back to classical TLS. Message content
is end-to-end encrypted either way. Caddy 2.10 or
newer, or any server built with Go 1.24 or newer, negotiates it by default.
nginx needs OpenSSL 3.5 or newer and the group named in its configuration, as
below.

### Caddy

Caddy gets you a certificate automatically and proxies WebSockets:

```caddy
relay.example.com {
    reverse_proxy 127.0.0.1:8080 {
        header_up X-Real-IP {remote_host}
    }
}
```

### nginx

```nginx
server {
    listen 443 ssl;
    server_name relay.example.com;

    ssl_certificate     /etc/letsencrypt/live/relay.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/relay.example.com/privkey.pem;

    # Post-quantum key exchange; requires nginx linked against OpenSSL 3.5+.
    ssl_protocols  TLSv1.3;
    ssl_ecdh_curve X25519MLKEM768;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;

        # Connections are long-lived; don't let the proxy cut idle sockets.
        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
    }
}
```

The last two lines matter: a Pigeon client holds an open WebSocket to receive
messages, and a short proxy timeout shows up as a relay that keeps dropping.

### A private CA

A relay on a private network can use a certificate from your own CA instead of
a public one. The terminal client trusts it when given the CA's root with
`--relay-ca <pem file>` (see
[the terminal client](terminal-client.md#relays-behind-a-private-ca)); without
it, the client refuses the relay with `invalid peer certificate: UnknownIssuer`.
The proxy still has to offer `X25519MLKEM768`. The iOS app trusts only roots
installed on the device.

## 3. Verify it

From anywhere:

```sh
curl https://relay.example.com/healthz   # -> ok
```

Check the post-quantum key exchange with OpenSSL 3.5 or newer. The handshake
must succeed and report `Negotiated TLS1.3 group: X25519MLKEM768`:

```sh
openssl s_client -groups X25519MLKEM768 -connect relay.example.com:443 </dev/null 2>&1 | grep -i 'group'
```

Then check the WebSocket endpoint upgrades (`websocat` or any WS client):

```sh
websocat wss://relay.example.com/ws
```

A connection that opens and stays open is a working relay. Depositing requires
no authentication (senders are anonymous to the relay); reading a mailbox
requires proving ownership of its key by signing a challenge, so nobody can
drain a mailbox they don't hold the private key for.

## 4. Add it in the app

In Pigeon: **Menu → Internet relays**, type your endpoint into the field at the
bottom of the relay list, and tap **Add**.

```
wss://relay.example.com/ws
```

Include the `/ws` path. The endpoint is the WebSocket route, not the bare host.
Your enabled relays are advertised in your contact card (QR code), which is how
contacts learn where to deposit ciphertext for you. When you add or remove a
relay, Pigeon sends your new card to each contact inside your chat with them,
so they start delivering to the new list without scanning your code again. A
pending message request does not get the update. A relay you remove is still
read until every contact has received the new card and the relay has nothing
left for you, or for 30 days at most.

You can keep several relays enabled at once for redundancy, and disable the
recommended one if you only want your own. Disabling every relay makes Pigeon
fully serverless again, and peers are reachable only over Bluetooth and local
Wi-Fi.

## Federation

Relays never talk to each other, so there is no server-to-server protocol to
configure and no network to join. Users advertise the relay URL(s) they can be
reached at; a sender deposits on *the recipient's* relays. Anyone can run one,
and users choose which to trust. A relay that serves only a few friends works
the same as a large one.

## Operating notes

- **Connection limits.** The relay caps all WebSockets globally and limits each
  client IP to 32 sockets and 12 invite publishes per minute. Set
  `PIGEON_TRUSTED_PROXY_IP` to the exact TCP peer address the relay sees for
  your proxy; only that peer's `X-Real-IP` header is trusted. Without this
  setting, all proxied clients share one per-IP quota. Make the relay port
  private and have the proxy overwrite `X-Real-IP` with its observed client IP.
- **Sizing.** Stored ciphertext is capped by the `MAX_TOTAL_BYTES` settings.
  Each connection can also hold one partly received message. On its own it
  holds up to about 521 KiB on `/group/ws` and 257 KiB on `/ws`, plus one
  4 KiB read. An authenticated `/group/ws` connection can receive a frame of
  up to about 5.7 MiB, and it reserves the bytes beyond its own 521 KiB from
  `PIGEON_RELAY_MAX_INBOUND_BYTES`. It returns them once the message is
  processed or the connection closes. A connection that waits 5 seconds for
  that budget is closed. With the defaults, the most the relay holds in
  partly received messages is 1,024 × (521 KiB + 4 KiB) + 256 MiB, about
  781 MiB. One client IP holds at
  most 32 × 5.2 MiB, about 167 MiB, of the budget, so a single address cannot
  take all of the default. Lower `PIGEON_RELAY_MAX_CONNECTIONS` and
  `PIGEON_RELAY_MAX_INBOUND_BYTES` on a small machine. A small VPS handles a
  community. A Welcome deposit is an ordinary authenticated group frame, so it
  counts against the same frame limit and inbound budget. Stored drops are
  capped by the `PIGEON_WELCOME_DROP_*` limits; a full relay answers `capacity`
  and never evicts a drop to make room.
- **Backups.** Back up `/var/lib/pigeon-relay` and the coordinator seed as one
  recovery set. Stop the relay for a filesystem copy, or use a SQLite-aware
  snapshot; copying only the main database files while WAL files are active can
  omit committed state. The backup includes pairwise envelopes still waiting for
their recipients and the Welcome drops in `welcome_drops.sqlite3`. Losing that
  file only means joiners who have not fetched their Welcome must be invited
  again.
- **Updates.** `docker pull` the `latest` tag and recreate the container.
  A versioned tag (for example `v0.6.0`) is published for pinning each time
  the relay's version changes.
- **Logs.** The relay does not log addresses or content. Don't add proxy access
  logs that record mailbox keys.
- **Push notifications** are not available to self-hosted relays. An APNs push
  can only be signed by the holder of the app's Apple key, so wake-up pushes
  come from the official relay only; a self-hosted relay still delivers whenever
  Pigeon is running or foregrounded.

## License

`pigeon-relay` is licensed **AGPL-3.0-only**. Running the stock image is
unrestricted. If you run a *modified* relay, §13 of the AGPL requires you to
offer its source to the users interacting with it over the network.

See the [Security Model](SECURITY_MODEL.md) §6.1 for the metadata trade-off of
remote delivery, and the
[pigeon-relay reference](https://github.com/isaiah-harville/Pigeon/tree/main/pigeon-relay)
for the wire protocol.
