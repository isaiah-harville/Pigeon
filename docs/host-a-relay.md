# Host a relay

A Pigeon relay is a blind ciphertext mailbox. It stores and forwards opaque
blobs, each addressed by a digest of the recipient's public key. Every Pigeon
message travels over one.

A relay cannot read your messages. It holds no message keys, keeps no
accounts, and never sees plaintext. The only key it holds is its own group
coordinator signing key. Pigeon clients enforce confidentiality,
authentication, forward secrecy, and the safety-number check end to end.
Relays are federated, so you can run your own instead of depending on someone
else's server.

!!! warning "Not audited"
    Pigeon is pre-release and has not been independently audited. A relay
    operator can see connection metadata, and can drop or delay ciphertext, but
    cannot read it. The metadata is which keys connect, when they connect, and
    about how much traffic they send.

## What you need

- A machine reachable from the internet, such as a small VPS, a homelab box
  behind a tunnel, or a Kubernetes cluster.
- Docker, or any other OCI runtime.
- A domain name and a TLS certificate. Pigeon clients connect over `wss://`.
  Terminate TLS at a reverse proxy in front of the relay.

The relay commits pairwise envelopes, group registrations, opaque group
ciphertext, capability state, dissolution tombstones, and coordinator receipt
chains to SQLite before it acknowledges them. A restart keeps every message
that is still waiting for its recipient. Mount the relay state directory on
persistent storage. Keep the stable coordinator signing seed in a separate
secret manager.

## 1. Run the container

!!! note "Upgrading a relay that used Ed25519"
    Relays from before the post-quantum release used Ed25519 keys. On its
    first start, the new relay deletes everything that an Ed25519 key bound.
    That is group registrations, retirement records, coordinator receipt logs,
    and queued pairwise and invite envelopes. None of it is usable after the
    change, because no client can prove ownership of an Ed25519 address or
    verify an Ed25519 receipt again. The relay logs one line with the number of
    rows it removed. It never logs keys or addresses.

    1. Back up the state directory if you want to keep a copy.
    2. Remove `PIGEON_COORDINATOR_SIGNING_SEED_HEX`. The relay refuses to start
       while it is set.
    3. Set a new `PIGEON_COORDINATOR_MLDSA65_SEED_HEX`.

    Clients must update before they can use the relay again.

```sh
openssl rand -hex 32 # store this in your secret manager
docker run -d --name pigeon-relay \
  --restart unless-stopped \
  -p 127.0.0.1:8080:8080 \
  -v pigeon-relay-state:/var/lib/pigeon-relay \
  -e PIGEON_COORDINATOR_MLDSA65_SEED_HEX='<stored 64-character hex seed>' \
  -e PIGEON_TRUSTED_PROXY_IP='<proxy address or range seen by the container>' \
  ghcr.io/isaiah-harville/pigeon/relay:latest
```

That is the whole deployment. The image is built for amd64 and arm64. It is
distroless and runs as a non-root user with no shell.

The `127.0.0.1` binding keeps the plain-HTTP port private, so only your reverse
proxy talks to it. Check that the relay answers:

```sh
curl http://127.0.0.1:8080/healthz   # prints ok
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
numeric value must be a positive integer. When a value is invalid, the relay
refuses to start and names the variable.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PIGEON_RELAY_ADDR` | `0.0.0.0:8080` | Listen address inside the container. |
| `PIGEON_RELAY_STATE_DIR` | `/var/lib/pigeon-relay` | Directory for the SQLite databases: `mailboxes.sqlite3`, `groups.sqlite3`, `coordinator.sqlite3`, `invites.sqlite3`, `welcome_drops.sqlite3`, `blobs.sqlite3`, and, with a push gateway, `push.sqlite3`. |
| `PIGEON_RELAY_MAX_CONNECTIONS` | `1024` | Maximum concurrent WebSocket connections across `/ws`, `/group/ws`, and `/blob/ws`. |
| `PIGEON_RELAY_MAX_INBOUND_BYTES` | `268435456` (256 MiB) | Relay-wide ceiling on partly received messages that authenticated `/group/ws` connections hold beyond each connection's own 521 KiB, and that `/blob/ws` connections hold beyond 16 KiB. At least one group frame (6007468 bytes). See Sizing under [Operating notes](#operating-notes). |
| `PIGEON_RELAY_MAX_OUTBOUND_BYTES` | `134217728` (128 MiB) | Relay-wide ceiling on group pages, Welcomes, and blobs that clients have asked for and not read yet. One client IP may hold a quarter of it. At least one group frame (6007468 bytes). |
| `PIGEON_RELAY_MAILBOX_IDLE_SECS` | `90` | How long a connection that reads a mailbox or invite inbox may send nothing, not even a WebSocket ping, before the relay closes it. Pigeon's clients ping every 15 to 20 seconds; the app's invite readers reconnect every 60, so keep it above 60. |
| `PIGEON_TRUSTED_PROXY_IP` | unset | The reverse proxies whose `X-Real-IP` header the relay trusts for per-IP limits: IP addresses and CIDR ranges, separated by commas. Ranges that cover every address are refused. See [Operating notes](#operating-notes). |
| `PIGEON_RELAY_TTL_SECS` | `2592000` (30 days) | How long the relay keeps an undelivered pairwise envelope. |
| `PIGEON_RELAY_MAX_QUEUE` | `2000` | Maximum envelopes kept per pairwise mailbox. A full mailbox refuses new mail. |
| `PIGEON_RELAY_MAX_MAILBOX_BYTES` | `67108864` (64 MiB), or the total if that is smaller | Maximum ciphertext kept per pairwise mailbox. At most `PIGEON_RELAY_MAX_TOTAL_BYTES`. |
| `PIGEON_RELAY_MAX_MAILBOXES` | `20000` | Maximum pairwise mailboxes that hold mail at once. |
| `PIGEON_RELAY_MAX_TOTAL_BYTES` | `536870912` (512 MiB) | Hard ceiling on stored pairwise ciphertext. |
| `PIGEON_GROUP_TTL_SECS` | `2592000` (30 days) | Lifetime of group ciphertext, and how long members can still read a group after it is dissolved. |
| `PIGEON_GROUP_REPLACED_CAPABILITY_TTL_SECS` | value of `PIGEON_GROUP_TTL_SECS` | How long a member capability that a membership change replaced can still read the group's coordinator log, and nothing else. A member that was offline uses it to learn its new capability. It also ends after 16 later replacements. |
| `PIGEON_GROUP_LEASE_SECS` | `2592000` (30 days) | Idle time before a group gives up its active slot. Its authorization and unexpired entries stay on disk. |
| `PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS` | `18` | Leading zero bits of SHA-256 proof of work required to register a new group, from 1 to 28. Benchmark on supported phones before you raise it. |
| `PIGEON_GROUP_MAX_GROUPS` | `10000` | Maximum active groups. Inactive authorization stays on disk. |
| `PIGEON_GROUP_MAX_CAPABILITIES` | `128` | Maximum member capabilities per group. At most 128. |
| `PIGEON_GROUP_MAX_ENTRY_BYTES` | `4456448` (4.25 MiB) | Maximum opaque group entry, which is one 4 MiB MLS object plus its envelope. At most the default. |
| `PIGEON_GROUP_MAX_ENTRIES` | `10000` | Maximum entries kept per group. |
| `PIGEON_GROUP_MAX_GROUP_BYTES` | `67108864` (64 MiB), or the total if that is smaller | Maximum ciphertext kept per group. At least `PIGEON_GROUP_MAX_ENTRY_BYTES`. |
| `PIGEON_GROUP_MAX_TOTAL_BYTES` | `536870912` (512 MiB) | Hard ceiling on group ciphertext. |
| `PIGEON_GROUP_MAX_FETCH_BYTES` | `4194304` (4 MiB) | Maximum group fetch response. |
| `PIGEON_INVITE_TTL_SECS` | `604800` (7 days) | How long the relay keeps opaque invite requests and replies. At most one year. |
| `PIGEON_INVITE_MAX_MAILBOXES` | `10000` | Maximum invite inboxes holding ciphertext. |
| `PIGEON_INVITE_MAX_ENTRIES` | `128` | Maximum envelopes kept per invite inbox. At most 128. |
| `PIGEON_INVITE_MAX_ENTRY_BYTES` | `87384` (about 85 KiB) | Maximum invite envelope, counted as the base64 text that clients publish. The default admits the largest envelope a client accepts (64 KiB). A joiner's post-quantum join material is about 64 KB as base64, so a lower value breaks invite joins. At most 256 KiB. |
| `PIGEON_INVITE_MAX_TOTAL_BYTES` | `67108864` (64 MiB) | Hard ceiling on invite ciphertext. |
| `PIGEON_INVITE_MAX_DEPOSITS_PER_MINUTE` | `120` | Deposit limit for each invite inbox, and separately for the whole relay. |
| `PIGEON_WELCOME_DROP_TTL_SECS` | `604800` (7 days) | How long a group Welcome waits on the relay for its joiners. A joiner who comes online later must be invited again. At most one year. |
| `PIGEON_WELCOME_DROP_MAX_BYTES` | `4456448` (4.25 MiB) | Maximum Welcome in one drop. At most the default, which fits the Welcome of a full 128-member group. |
| `PIGEON_WELCOME_DROP_MAX_PER_GROUP` | `32` | Maximum unexpired drops that one group holds at once. |
| `PIGEON_WELCOME_DROP_MAX_GROUP_BYTES` | `33554432` (32 MiB) | Maximum Welcome bytes that one group holds at once. At least `PIGEON_WELCOME_DROP_MAX_BYTES`. |
| `PIGEON_WELCOME_DROP_MAX_TOTAL_BYTES` | `1073741824` (1 GiB) | Hard ceiling on stored Welcome drops. At least `PIGEON_WELCOME_DROP_MAX_GROUP_BYTES`. |
| `PIGEON_COORDINATOR_MAX_PER_EPOCH` | `256` | Candidate commits kept per group epoch. |
| `PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH` | `8` | Candidate commits kept per member capability per epoch. At most `PIGEON_COORDINATOR_MAX_PER_EPOCH`. |
| `PIGEON_COORDINATOR_MAX_LOG_BYTES` | `67108864` (64 MiB), or the total if that is smaller | Maximum candidate commits kept per group, in bytes. A 128-member group's ordinary commit is under 256 KiB. |
| `PIGEON_COORDINATOR_MAX_LOGS` | value of `PIGEON_GROUP_MAX_GROUPS` | Maximum group logs holding candidates. Receipt heads stay on disk. |
| `PIGEON_COORDINATOR_MAX_CANDIDATES_PER_LOG` | `10000` | Maximum candidates kept per group log. |
| `PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES` | `4456448` (4.25 MiB) | Maximum opaque MLS candidate, which is one 4 MiB MLS object plus its envelope. At most the default. |
| `PIGEON_COORDINATOR_MAX_TOTAL_BYTES` | `268435456` (256 MiB) | Hard ceiling on stored candidates. |
| `PIGEON_COORDINATOR_MAX_FETCH_BYTES` | `4194304` (4 MiB) | Maximum coordinator fetch response. |
| `PIGEON_COORDINATOR_TTL_SECS` | `2592000` (30 days) | How long the relay keeps a candidate. |
| `PIGEON_COORDINATOR_MLDSA65_SEED_HEX` | required in release builds | Stable 32-byte ML-DSA-65 seed (FIPS 204 `ξ`) as 64 hex characters, from `openssl rand -hex 32`. A debug build without it uses a random seed. |
| `PIGEON_COORDINATOR_SIGNING_SEED_HEX` | must be unset | The old Ed25519 seed. The relay refuses to start while it is set. Remove it, and never reuse its value as the ML-DSA-65 seed. |

A per-item size limit must not exceed its total-byte ceiling. A fetch limit
must not exceed its ceiling either.

### Attachment blobs

Photos, videos, and files reach the relay as encrypted blobs of at most 1 MiB
over `/blob/ws`, stored in `blobs.sqlite3`. A blob is charged to a scope: the
recipient's mailbox for a 1:1 attachment, the group for a group one. Each scope
holds at most 4,096 blobs. A full scope or relay refuses new blobs and never
evicts stored ones.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PIGEON_RELAY_BLOB_TTL_SECS` | `2592000` (30 days) | How long a blob is kept. A blob is deleted earlier once each of its readers has had three fetches: 45 for a 1:1 blob, enough for the most devices two people can have, and three times the reader count the sender gave for a group blob. A relay older than 0.10.1 allows three for a 1:1 blob. At most one year. |
| `PIGEON_RELAY_BLOB_SCOPE_BYTES` | `1073741824` (1 GiB) | Maximum blob bytes one mailbox or group holds at once. At least one blob (1048592 bytes) and at most `PIGEON_RELAY_BLOB_TOTAL_BYTES`. |
| `PIGEON_RELAY_BLOB_TOTAL_BYTES` | `10737418240` (10 GiB) | Hard ceiling on stored blobs. Budget this much disk. |

The official relay also runs an APNs push gateway, configured by the variables
below. So does the relay of an app that embeds the Pigeon SDK, with that app's
own key and bundle ID (see
[Background execution on iOS](pigeon-client/swift.md#background-execution-on-ios)).
Any other relay leaves them unset and never sends pushes. The gateway starts
only when the team ID, the key ID, the topic, and one of the two key variables
are all set. When only some of them are set, the relay names the missing
variables at startup.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PIGEON_APNS_TEAM_ID` | unset | Apple Developer team ID (JWT `iss`). |
| `PIGEON_APNS_KEY_ID` | unset | APNs auth key ID (JWT `kid`). |
| `PIGEON_APNS_TOPIC` | unset | App bundle ID, used as the APNs topic. |
| `PIGEON_APNS_KEY_PEM` | unset | The `.p8` auth key as inline PEM. Takes precedence over `PIGEON_APNS_KEY_PATH`. |
| `PIGEON_APNS_KEY_PATH` | unset | Path to the `.p8` auth key file. |
| `PIGEON_APNS_HOST` | `api.push.apple.com` | APNs host. Use `api.sandbox.push.apple.com` for development builds. |
| `PIGEON_APNS_MIN_INTERVAL_SECS` | `30` | Minimum gap between pushes to one mailbox, or to one reader of a group. Deposits inside the gap get one push when it ends, if anything still waits. |
| `PIGEON_APNS_TOKEN_TTL_DAYS` | `90` | Days the relay keeps a push registration that no client renews. At most 365. A phone that is not opened for longer gets no alerts until it is. |
| `PIGEON_APNS_ALERT_TITLE` | `New message` | Title of every push alert. At most 120 printable characters; empty means the default. It is the same for every message, so it must not name a sender or a chat. |
| `PIGEON_APNS_ALERT_BODY` | `Open Pigeon to read your message.` | Body of every push alert, under the same rules. An app's notification service extension usually replaces both; iOS shows them when the extension does not finish in time. |

The `.p8` key is a secret. Mount it read-only, and keep it out of images and
logs.

Lower ciphertext TTLs and queue sizes keep less data, and deliver less. When a
group's lease ends, the group gives up its active slot. The relay still keeps
its authorization generation, capabilities, cursors, sequence, and coordinator
receipt history. A current member can reactivate the group when a slot is
free. Budget disk for that retained state, because the active-group limit is
not a disk limit. Keep the group and coordinator TTLs equal, so that a group's
final MLS commit can be delivered for as long as its ciphertext.

Never rotate the coordinator seed for an existing deployment. Clients
authenticate its public key as part of group policy, so a new seed means an
explicit recovery in the app.

`PIGEON_RELAY_MAX_MAILBOXES` and `PIGEON_RELAY_MAX_TOTAL_BYTES` cap pairwise
storage. They matter because anyone can deposit. A sender is anonymous to the
relay, so there is no account to rate limit. Past a limit,
the relay refuses the new deposit with `relay at capacity` and never drops mail
it accepted. The sender's client keeps the message and tries again.

Refusing means that a flood can block a mailbox until its owner next connects
and takes the mail, or until the envelopes expire. To keep one sender from
doing that alone, the first half of each limit is open to everyone, and in the
second half each client IP has an allowance: 1/64 of the limit at once (always
enough for one item), refilled at the rate that fills that half in a week. The
same rule covers mailboxes, each mailbox's queue and bytes, group entries,
commits, Welcomes, blobs, invites, and active groups. A relay under half of its
limits holds no one back. The counters live in memory, never in logs or on
disk.

## 2. Terminate TLS

Clients require `wss://`, so the proxy must upgrade WebSocket connections and
serve a valid certificate. Point it at `http://127.0.0.1:8080`.

The proxy must also negotiate the post-quantum TLS 1.3 key exchange
`X25519MLKEM768`. The terminal client and the iOS app from 2.6.0 offer no other
group. Against a proxy without it, every terminal client handshake fails with
`relay <host> does not offer post-quantum TLS (X25519MLKEM768)`, and the app
shows **Update TLS** beside the relay. Older versions of the app fall back to
classical TLS there. Message content is end-to-end encrypted either way.

Caddy 2.10 or newer, and any server built with Go 1.24 or newer, negotiate
`X25519MLKEM768` by default. nginx needs OpenSSL 3.5 or newer and the group
named in its configuration, as in the example below.

### Caddy

Caddy gets a certificate for you and proxies WebSockets:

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

    # Needs nginx linked against OpenSSL 3.5 or newer.
    ssl_protocols  TLSv1.3;
    ssl_ecdh_curve X25519MLKEM768;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;

        proxy_read_timeout 3600s;
        proxy_send_timeout 3600s;
    }
}
```

Keep the two timeout lines. A Pigeon client holds a WebSocket open to receive
messages. With a short proxy timeout, the relay looks like it keeps dropping
the connection.

### A private CA

A relay on a private network can use a certificate from your own CA instead of
a public one. Give the terminal client the CA's root with
`--relay-ca <pem file>`, as described in
[Relays behind a private CA](terminal-client.md#relays-behind-a-private-ca).
Without it, the client refuses the relay with
`certificate refused: relay relay.example.com: UnknownIssuer`. The proxy still
has to offer `X25519MLKEM768`.

The iOS app trusts the roots that iOS trusts, which include one you install on
the iPhone:

1. Open the root certificate on the iPhone, for example from AirDrop or Files,
   and install the profile in **Settings**.
2. In **Settings > General > About > Certificate Trust Settings**, turn on full
   trust for it.

iOS sets rules of its own for the relay's certificate. It must name the relay's
host in `subjectAltName`, list `serverAuth` as an extended key usage, and be
valid for 825 days or less. Configure the proxy to send every intermediate
certificate. If one is missing, iOS tries to download it from the address in the
certificate, which it does not do for an address on a private network. The app
shows **Certificate refused** beside a relay whose certificate iOS does not
accept.

An app that embeds `PigeonClientSDK` follows the same rules, and can also ship
your root itself, as `relayCaFile`. Those rules do not apply to a certificate
from that root.

## 3. Verify it

From any machine, check that the relay answers over TLS:

```sh
curl https://relay.example.com/healthz   # prints ok
```

Check the post-quantum key exchange with OpenSSL 3.5 or newer. The handshake
must succeed and report `Negotiated TLS1.3 group: X25519MLKEM768`.

```sh
openssl s_client -groups X25519MLKEM768 -connect relay.example.com:443 </dev/null 2>&1 | grep -i 'group'
```

Then check that the WebSocket endpoint upgrades, with `websocat` or any other
WebSocket client:

```sh
websocat wss://relay.example.com/ws
```

A connection that opens and stays open is a working relay. Senders are
anonymous to the relay, so a deposit needs no authentication. To read a
mailbox, a client signs a challenge with the mailbox's key, so nobody can drain
a mailbox without its private key.

## 4. Add it in the app

1. In Pigeon, open **Menu**, then **Internet relays**.
2. Type your endpoint into the field at the bottom of the relay list.
3. Tap **Add**.

```
wss://relay.example.com/ws
```

Include the `/ws` path. The endpoint is the WebSocket route, not the bare host.

Your contact card, the payload in your QR code, lists your enabled relays.
Contacts deposit ciphertext for you on those relays. When you add or remove a
relay, Pigeon sends your new card to each contact inside your chat with them,
so they deliver to the new list without scanning your code again. A pending
message request does not get the update. Pigeon still reads a relay you remove
until every contact has the new card and the relay has nothing left for you,
or for 30 days at most.

You can keep several relays enabled at once, so that one relay going down does
not stop delivery. You can also disable the recommended relay and use only
your own. With every relay disabled, nobody can deliver messages to you, and the
app says so.

## Federation

Relays never talk to each other, so there is no server-to-server protocol to
configure and no network to join. Each user advertises the relay URLs where
they receive, and a sender deposits on the recipient's relays. Anyone can run a
relay, and each user chooses which relays to trust. A relay that serves a few
friends works the same as a large one.

## Operating notes

- **Connection limits.** The relay caps all WebSockets globally. It limits each
  client IP to 32 sockets, 12 invite publishes per minute, and 60 new groups at
  once, then one every two minutes. An IPv6 client counts by its /64 network.
  Set `PIGEON_TRUSTED_PROXY_IP` to the TCP peer address that the relay sees for
  your proxy. The relay trusts the `X-Real-IP` header only from there. Without
  this setting, all proxied clients share one IP's limits: 32 sockets in all,
  and one allowance for storage. Keep the relay port private, and have the
  proxy overwrite `X-Real-IP` with the client IP it observes.
  If the proxy's address changes, as a pod's does in Kubernetes, use a range,
  such as `10.42.3.0/24`, or a list, such as `10.0.0.5,10.42.3.0/24`. Every host
  in a range can claim any client address and so escape the per-IP limits, so
  the range must hold only the proxy. Where it can't, as with a cluster's whole
  pod range, let only the proxy reach the relay's port, with a NetworkPolicy.
- **Readers per mailbox.** Two connections may read one mailbox or invite inbox
  at once. A third replaces the oldest, which the relay closes.
- **Sizing.** The `MAX_TOTAL_BYTES` settings cap stored ciphertext. An active
  group also takes about 100 bytes of memory for each member capability, 26 KB
  at most; its public keys, up to 0.5 MB, stay on disk. Each
  connection can also hold one partly received message. Without the shared
  budget, a connection holds up to about 521 KiB on `/group/ws` and 257 KiB on
  `/ws`, plus one 4 KiB read. An authenticated `/group/ws` connection can
  receive a frame of up to about 5.7 MiB. It reserves the bytes beyond its own
  521 KiB from `PIGEON_RELAY_MAX_INBOUND_BYTES`, and returns them when the
  message is processed or the connection closes. The relay closes a connection
  that waits 5 seconds for that budget.
  With the defaults, the relay holds at most 1,024 × (521 KiB + 4 KiB) +
  256 MiB, about 781 MiB, in partly received messages. One client IP holds at
  most 32 × 5.2 MiB, about 167 MiB, of the budget, so a single address cannot
  take all of the default. On a small machine, lower
  `PIGEON_RELAY_MAX_CONNECTIONS` and `PIGEON_RELAY_MAX_INBOUND_BYTES`. A small
  VPS is enough for a community.
  A `/blob/ws` connection holds up to 16 KiB of its own and draws each binary
  frame beyond that, about 1 MiB, from the same budget. The 781 MiB figure
  above leaves blob frames out, so add about 1 MiB for each blob upload you
  expect at once.
  Replies count too. A connection queues about 257 KiB of replies, one largest
  envelope, and up to 256 small frames of at most 1 KiB. The relay reads no
  further request from a client that leaves more unread, and mail stays in the
  store until there is room to send it. A larger reply reserves all its bytes
  from `PIGEON_RELAY_MAX_OUTBOUND_BYTES`. The relay closes a connection whose
  client takes no bytes for 60 seconds, or whose reply waits 60 seconds for
  that budget. With the defaults, unread replies hold at most 1,024 × 513 KiB +
  128 MiB, about 641 MiB, and one client IP at most 48 MiB. The kernel buffers
  up to 256 KiB more in each direction for a connection that is not being read.
  A Welcome deposit is an ordinary authenticated group frame, so it counts
  against the same frame limit and inbound budget. The
  `PIGEON_WELCOME_DROP_*` limits cap stored drops. A full relay answers
  `capacity` and never evicts a drop to make room.
- **Small containers.** Mail, group entries, and commits waiting for delivery
  are held in memory as well as on disk, so the defaults need more than 2 GiB if
  every limit is reached. In a container with 128 MiB, set:

    ```yaml
    PIGEON_RELAY_MAX_CONNECTIONS: "512"
    PIGEON_RELAY_MAX_INBOUND_BYTES: "8388608"      # 8 MiB
    PIGEON_RELAY_MAX_OUTBOUND_BYTES: "8388608"     # 8 MiB
    PIGEON_RELAY_MAX_TOTAL_BYTES: "16777216"       # 16 MiB
    PIGEON_GROUP_MAX_TOTAL_BYTES: "8388608"        # 8 MiB
    PIGEON_COORDINATOR_MAX_TOTAL_BYTES: "8388608"  # 8 MiB
    ```

    Under a load test in a container with 128 MiB and a tenth of a CPU, relay
    0.9.2 peaked at 98 MiB with these values: storage full, 400 open
    connections, 64 clients that asked for data and never read it, and 16 that
    stopped halfway through sending 5.9 MB. With the defaults, the same
    container ran out of memory while storage filled. The values do not cover
    every connection misbehaving at once, so give the relay more memory if you
    can. Attachments, Welcomes, and invites stay on disk and need no change.

    Lower limits never delete anything: the relay keeps what it already holds
    and refuses new items until there is room. That also means a relay already
    holding more than the new limits needs the memory for it. Relays before
    0.9.2 refuse to start when a group or commit limit is below what they hold,
    so update first, then lower the limits.
- **Backups.** Back up `/var/lib/pigeon-relay` and the coordinator seed as one
  recovery set. Stop the relay for a filesystem copy, or use a SQLite-aware
  snapshot. A copy of only the main database files, taken while WAL files are
  active, can miss committed state. The backup includes pairwise envelopes
  still waiting for their recipients, and the Welcome drops in
  `welcome_drops.sqlite3`. If you lose that file, the only effect is that
  joiners who have not fetched their Welcome must be invited again. If you
  lose `blobs.sqlite3`, photos, videos, and files that have not been fetched
  yet show as no longer available. Their messages still arrive.
- **Push registrations.** A relay with a push gateway keeps `push.sqlite3`,
  readable by its owner only: mailbox addresses, device tokens, and the day each
  was last registered. Whoever gets that disk or a backup of it can link a push
  token to a mailbox, but reads no message. The relay deletes a registration
  when the client unregisters it, when APNs reports the token dead, or after
  `PIGEON_APNS_TOKEN_TTL_DAYS`. A backup keeps what it copied, so delete old
  backups. Starting the relay without the APNs settings deletes the file. It
  takes about 8 MiB for 50,000 mailboxes with one phone each, and at most about
  110 MiB.
  A relay older than 0.10.0 ignores the file. If you go back to one, delete
  `push.sqlite3`, `push.sqlite3-wal`, and `push.sqlite3-shm`. Otherwise a phone
  that turns push off in the meantime is registered again when you return to
  0.10.0, for up to 90 days. After you delete them, phones register again as
  they open the app.
- **Updates.** Run `docker pull` on the `latest` tag and recreate the
  container. Each time the relay's version changes, a versioned tag such as
  `v0.8.0` is published for pinning. Relay 0.8.0 speaks relay mailbox
  protocols 5 and 6, group relay protocols 9 and 10, and blob protocol 1, so
  clients on the older and newer versions both work. It needs no new
  configuration.
- **Logs.** The relay does not log addresses or content. Don't add proxy access
  logs that record mailbox keys.
- **Push notifications.** Self-hosted relays cannot send them. Only the holder
  of the app's Apple key can sign an APNs push, so wake-up pushes come from the
  official relay only. A self-hosted relay still delivers whenever Pigeon is
  running or in the foreground.

## License

`pigeon-relay` is licensed `AGPL-3.0-only`. You can run the stock image
without restriction. If you run a modified relay, §13 of the AGPL requires you
to offer its source to the users who interact with it over the network.

[Security Model](SECURITY_MODEL.md) §6.1 covers the metadata that remote
delivery exposes. The
[pigeon-relay README](https://github.com/isaiah-harville/Pigeon/tree/main/crates/pigeon-relay)
documents the wire protocol.
