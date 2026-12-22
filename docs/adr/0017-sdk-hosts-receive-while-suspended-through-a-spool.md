# 0017. SDK hosts receive while suspended through a spool

- Status: Accepted
- Date: 2026-12-21

## Context

An iOS app that embeds `PigeonClientSDK` loses its relay connections when iOS
suspends it. The client's tokio runtime stops with the app, and mail waits on
the relay until the user opens the app again. A relay keeps an envelope for
30 days at most (`DEFAULT_TTL_SECS`), so an app left closed loses mail. The
Pigeon app already solves this for itself
([ADR 0010](0010-receiving-while-locked-is-always-on.md)): its relay pushes a
fixed alert, its notification service extension moves the mailbox into a
fsynced spool, and the app applies the spool after unlock.

An SDK host has none of that. Its users' relays have no APNs key for the
host's bundle ID. Its extension cannot open the vault: Argon2id needs 64 MiB,
an extension gets about 24 MB, and a suspended app still holds the vault's
lock. And each message must still reach the host exactly once (ADR 0006).

## Decision

The host's own relay pushes, and the host's extension drains into a spool
with the root seed alone.

- **Push.** The host runs `pigeon-relay` with its own APNs key and its bundle
  ID as the topic. Its users advertise that relay. The relay sends the same
  content-free alert as the official relay, with the text the host sets in
  `PIGEON_APNS_ALERT_TITLE` and `PIGEON_APNS_ALERT_BODY`. The defaults give the
  official payload byte for byte. There is no wire change.
- **Token.** `MessagingClient.setPushToken` stores the APNs token. Each
  mailbox subscription on a relay the user advertises sends `register_push`
  after the relay's `ok`. A dropped relay never gets the token.
- **Custody.** The chain is relay, spool, core, host. No holder deletes its
  copy before the next one has made its own durable.
  - `BackgroundDelivery.enable` copies the 32-byte root seed into a Keychain
    item shared by the app and its extension only:
    `afterFirstUnlockThisDeviceOnly`, not synchronizable. It also writes
    `wake.json` (advertised relays, token, relay CA), which holds no secret.
  - On each push, `PigeonNotificationService` calls
    `drain_mailbox_to_spool`. For each relay, the drainer signs the mailbox
    challenge with the seed. It writes each envelope to the spool, fsyncs the
    file and the directory, and only then acks. It stops at the first
    envelope the spool refuses. It never acks a `signal`, never decrypts, and
    never opens the vault.
  - On launch, the host calls `receiveSpooled` before `start`. Each entry goes
    through the same `Client::receive` as live delivery. The spool deletes an
    entry only after the core has sealed its checkpoint.
  - The existing `next_event` and `ack` contract hands each message to the
    host, keyed by a stable event id.
  - `BackgroundDelivery.disable` applies the spool before it deletes it,
    because the relay no longer holds those envelopes. It first moves the
    directory aside, so an extension still draining finds no spool and acks
    nothing more. `Spool::store` never creates a missing directory for the
    same reason.
- **Overlap is deduplicated three times.** The spool names each file by the
  SHA-256 of the envelope. The core skips a command it has applied (the last
  1,024). The host deduplicates by event id. Running `receiveSpooled` before
  `start` keeps a replay after a crash inside the core's window.
- **One spool.** `pigeon_client::spool::Spool` is the only reader and writer.
  It uses the format and bounds of the app's `MailboxSpool`: one
  `<15-digit stamp>-<sha256 hex>.envelope` file per envelope, where the stamp is
  the time in ms or one more than the highest stamp there, and at most 2,000
  entries, 64 MiB, and 512 KiB per entry. The drainer is written once, in
  Rust. So the extension uses `pigeon-client`'s `X25519MLKEM768`-only TLS and
  frames.

- **The Pigeon app uses the same design** when it moves onto the SDK. Each
  locked-device path in `AGENTS.md` maps onto it:
  - *Running, then locked.* The started client keeps receiving. The storage
    and wake directories stay at `completeUntilFirstUserAuthentication`, so
    every write still lands.
  - *Cold background relaunch while locked.* If the vault cannot open, the
    app calls `drain()` instead of buffering in memory. Nothing is decrypted,
    and nothing is acked before the spool holds it.
  - *Push while the app is not running.* The extension spools, and the app
    applies the spool after unlock.
  The spool's file format is the app's `MailboxSpool` format. Bluetooth plays
  no part.
- **A host's own server may send the wake-up** instead of the relay. Any push
  with `mutable-content` runs the extension, and it drains on every push.
  The relay then holds no APNs key and no token. The host's server learns
  only what the host app tells it.

## What an attacker gains

- **A copy of the root seed in the Keychain.** If the host uses
  `KeychainPassphrase`, someone who can read the host's Keychain after first
  unlock can already read the passphrase and open the vault. The copy adds no
  new class of exposure. It does add a reader, the extension, so the access
  group must be shared by the app and its extension only.
- **With a passphrase the user types,** enabling background delivery removes
  the passphrase's protection from the root key only. An attacker who
  extracts the Keychain of a phone unlocked once since boot can then do two
  things. They can authenticate to the user's mailbox and drain it, which
  deletes pending ciphertext they cannot read. And they can sign as the root
  identity, so they can bind new MLS leaves and pose as the user to a new
  contact. They gain no history, MLS secrets, or contacts, which stay in the
  vault. This is the exposure ADR 0010 accepted for the app. Enabling stays
  the host's choice.
- **The host's relay** learns which device token belongs to which mailbox, and
  when mail arrives. The official relay learns the same for the app. The
  extension's subscription is an ordinary authenticated subscribe.
- **Apple** sees push timing for the host's bundle ID. The payload stays
  content-free.
- The mailbox challenge transcript is unchanged, so the `MailboxOwner` model in
  `formal/` covers the drainer unchanged.

## Alternatives considered

- **Move the app's Swift drainer and spool into the SDK.** It is proven on
  devices, and it adds no Rust to the extension. But it is app code, not
  MPL-2.0, so moving it needs the maintainers' consent. URLSession's TLS is not
  `X25519MLKEM768`-only. It would need hand-written trust code for a private
  CA. And it would be a third copy of the mailbox handshake, in Swift only,
  while the SDK targets more platforms.
- **The extension only shows the alert, and the host drains on launch.** This
  is the simplest design, and the existing chain is already exactly once. But
  the device holds nothing until the user opens the app, and mail is lost
  after the relay's TTL. It remains the fallback when the extension cannot
  read the seed.
- **Silent push (`content-available`).** iOS throttles background pushes and
  does not deliver them after a force quit. Adding the key to the official
  payload would also start background launches of the released app.
- **`BGAppRefreshTask` only.** iOS schedules it when it chooses, not when mail
  arrives, and it does not run after a force quit. It stays an optional extra
  drain that also renews the token after a relay restart.
- **The extension opens the vault.** Argon2id needs 64 MiB against an
  extension's limit, a suspended app holds the vault's lock, and an extension
  must never touch core state.
- **A delegate key for relay authentication.** The extension would hold a key
  that can only read the mailbox, not the root seed. But the relay binds a
  mailbox to the hash of the root public key and checks a root signature.
  Delegation is a wire change across the relay, the app, and the
  `mailbox_ownership` model. It is worth doing later, for the app and the SDK
  together.

## Consequences

- An SDK host receives 1:1 messages while iOS suspends it, and records each
  one once after it resumes. It needs a relay that holds its APNs key, or a
  server of its own that sends the wake-up.
- A group message alone does not wake the host. The group relay keeps its log,
  and the host reads it after `start`.
- The SDK sends no `unregister_push`. A relay keeps a token until it restarts
  or APNs reports it invalid. A relay restart forgets every token until the
  app or an optional `BGAppRefreshTask` drain connects again.
- The extension links the SDK's static library. Its peak memory on a device is
  not measured yet. Measure it under Instruments before release.
- The app and the SDK keep two spool implementations with one file format
  until the app moves onto the SDK and its Swift spool is deleted.
