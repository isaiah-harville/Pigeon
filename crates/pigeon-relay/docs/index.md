# pigeon-relay

`pigeon-relay` is the Rust zero-knowledge relay server. It is a blind,
federated ciphertext mailbox for peers who are out of local range.

The relay stores and forwards opaque ciphertext addressed by a mailbox address,
which is a SHA-256 digest of the recipient's ML-DSA-65 public key. It cannot
read messages, authenticate content, or forge trusted sessions. Pigeon clients
provide those properties end to end.

## Durable state and restarts

The relay writes each pairwise envelope to SQLite (`mailboxes.sqlite3`) before
it replies `published`, because the sender treats that receipt as final and
deletes its own copy. The relay deletes an envelope when its recipient
acknowledges it, when it expires, or when the queue and byte limits evict it. A
restart restores every envelope that is still held. If a write fails, the relay
stops. It never acknowledges a deposit that a restart would lose.

Group mailboxes and the MLS coordinator are durable too. The relay commits
group registrations, opaque group entries, capability state, cursors,
dissolution tombstones, coordinator candidates, and signed receipt chains to
SQLite before it acknowledges a change. `PIGEON_RELAY_STATE_DIR` sets their
directory, which defaults to `/var/lib/pigeon-relay` in the container. Mount
that directory on persistent storage:

```sh
docker run -p 8080:8080 \
  -v pigeon-relay-state:/var/lib/pigeon-relay \
  -e PIGEON_COORDINATOR_MLDSA65_SEED_HEX="<64-hex-character-secret>" \
  ghcr.io/isaiah-harville/pigeon/relay:latest
```

Release builds require the coordinator's ML-DSA-65 seed. Generate it from a
cryptographically secure source, keep it in a secret manager, and keep it the
same across restarts. Startup fails if the configured seed does not match the
coordinator key bound into the stored receipt logs. Don't rotate the seed for
an existing deployment unless the clients run an explicit coordinator recovery.

## Data retained at rest

The durable database holds opaque MLS ciphertext and coordinator candidates. It
also holds the group-level metadata that authorization, ordering, replay
prevention, retention, and recovery need. That metadata is group and capability
IDs, sequence and cursor state, timestamps, sizes, revocations, dissolution
tombstones, and signed coordinator receipts. The database holds no message
plaintext and no private client keys. A relay operator can still read and keep
this metadata until a TTL or cursor reclamation removes it.

The pairwise journal holds each envelope's mailbox address, relay-assigned ID,
timestamp, and opaque ciphertext until the envelope is acknowledged or expires.
A relay with a push gateway keeps device tokens on disk, for
90 days without renewal.

## Backups

Back up `PIGEON_RELAY_STATE_DIR` and the coordinator signing seed as one
recovery set. Stop the relay before a filesystem copy, or use a SQLite-aware
snapshot. A copy of only the main database files, taken while WAL files are
active, can miss committed state. Restrict the backup and the live volume to
the relay operator. The relay cannot read the ciphertext, but the backup still
holds sensitive traffic metadata.

[Host a relay](https://docs.pigeonwire.app/host-a-relay/) has deployment
examples and the complete configuration table.
[Security Model](https://docs.pigeonwire.app/SECURITY_MODEL/) §6.1 analyzes
trust and metadata.

## Checks

```sh
cargo fmt --check --manifest-path crates/pigeon-relay/Cargo.toml
cargo clippy --manifest-path crates/pigeon-relay/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path crates/pigeon-relay/Cargo.toml
```
