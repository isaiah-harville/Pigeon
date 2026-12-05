# PigeonClientSDK

A Swift package that embeds Pigeon messaging in another app: 1:1 chats, groups,
invite links, message requests and blocking, relay changes, and contacts
vouched for by the host's own account system. It wraps
[`pigeon-client`](../../pigeon-client) through UniFFI, so the host gets the
same delivery code as the `pigeon` terminal client and the end-to-end harness.
It does not need the Pigeon app.

License: [MPL-2.0](LICENSE), like the rest of the SDK path
([ADR 0007](../../docs/adr/0007-the-sdk-path-is-mpl-2-0.md)). A closed app can
link it; changes to Pigeon's own files stay MPL-2.0.

## Build

The XCFramework and the generated Swift bindings are build products, not
committed:

```sh
bash pigeon-ffi/build-xcframework.sh --sdk
swift test --package-path Pigeon/PigeonClientSDK
```

The first command builds `pigeon-ffi` with its `sdk` feature for iOS devices,
the iOS simulator, and macOS (arm64 only), and writes
`PigeonClientSDKBindings.xcframework` and `Sources/PigeonClientSDK/Generated/`.
The SDK builds with the workspace's `sdk` profile (fat LTO, size-optimized),
so it adds about 6.8 MB to an arm64 iOS app; `scripts/measure-sdk-size.sh`
measures it. `swift test` runs the offline tests and skips the live one. To run the live
test against a real relay behind the post-quantum TLS proxy:

```sh
scripts/e2e.sh --swift
```

## What the host supplies

- **A storage directory** only this client uses. The vault there holds the
  identity seeds, the core checkpoint, and the contact directory, each sealed
  with XChaCha20-Poly1305. One client opens a directory at a time; a second
  gets `MessagingError.Busy`.
- **A passphrase**, stretched with Argon2id (64 MiB, 3 passes). A host whose
  users do not type one keeps a random one in the Keychain with
  `KeychainPassphrase.loadOrCreate(service:account:)`. That item never syncs
  and is readable after the first unlock, so a locked device can still open
  the vault.
- **Relay URLs** (`wss://`), read and advertised on this user's card.
- **Optionally, extra relay roots**: `relayCaFile`, a PEM file, for relays
  behind a private CA. It is added to the WebPKI roots, as the CLI's
  `--relay-ca`. TLS offers only `X25519MLKEM768`.
- **Optionally, a key directory**: a type conforming to `KeyDirectory` that
  maps the host's account ids to Pigeon contact cards. Contacts it vouches for
  message directly and show "vouched by <name>" until the user compares
  safety numbers ([ADR 0008](../../docs/adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).

## Minimal host

```swift
import PigeonClientSDK

let storage = appSupport.appendingPathComponent("pigeon").path
let config = MessagingConfig(
  storageDir: storage,
  passphrase: try KeychainPassphrase.loadOrCreate(service: "com.example.app", account: "pigeon"),
  relayCaFile: nil)

// Both block while Argon2id runs; call them off the main actor.
let client = messagingIdentityExists(storageDir: storage)
  ? try MessagingClient.open(config: config)
  : try MessagingClient.create(config: config, name: "Ada", relays: ["wss://relay.example/ws"])

try client.start()
Task {
  for await update in client.updates {
    if case .status(let line) = update { log.debug("\(line)") }
    try client.drainEvents { event in
      try store.record(event)  // durable, keyed by event.id
    }
  }
}

let bob = try client.addContact(card: scannedQRPayload, mutual: true)
let messageId = try client.sendText(memberId: bob.memberId, text: "hi")
```

## The event contract

Delivery is at least once. `nextEvent()` returns the oldest event the host has
not acknowledged, and keeps returning it, with the same id, until
`ack(id:)`, also after the app is killed and the client reopened. Record each
event durably, keyed by `id`, then acknowledge it. Only then does the client
send the sender's delivery receipt and let the core forget the event.
`drainEvents` does exactly that and stops at the first event `record` throws
on. Message history belongs to the host: the SDK keeps none.

`updates` yields `.eventsReady` when events may be waiting and `.status` lines
about relay connectivity. Every call that changes state wakes the relay
connections itself.

## Ids and trust

Member, group, and request ids are lowercase hex. Each `Contact` carries a
`TrustLevel`: `.unverified` (a link or a stranger's request),
`.directoryVouched(directory:account:)`, or `.verifiedInPerson` (a mutual QR
swap, or `markVerified` after comparing `safetyNumber`). Show it on every
contact. A `.directoryKeyChanged` event means the directory now maps an
account to a different identity; show it prominently.

## Errors

Every throwing call throws `MessagingError`. `.WrongPassphrase`,
`.AlreadyExists`, `.NotInitialized`, and `.Busy` are about the storage
directory. The rest carry a message a host can show: `.Storage` (a vault read
or write failed, so the change did not persist), `.Unknown` (no such contact,
group, invite, request, or event), `.Invalid` (malformed card, link, URL,
name, or attestation), `.Refused` (not allowed now: a group role, a change
still being ordered, a full request inbox), `.Relay`, and `.Core`.

## Not solved: background execution on iOS

The relay connections run on a tokio runtime with two worker threads inside
the client. iOS suspends an app shortly after it leaves the foreground, and
with it those threads and their WebSockets. Nothing in this package keeps them
alive, and this has not been tested on a device. Expect:

- While suspended, nothing is received or sent. Queued messages stay sealed in
  the vault and go out after the app returns to the foreground; relays hold
  incoming envelopes until then.
- After resuming, sockets may be dead without an error. Their heartbeat and
  idle deadline (20 s and 60 s) replace them, or the host calls `stop()` and
  `start()` when the app becomes active.
- Background `URLSession`, push wake-ups, and a notification service extension
  that spools ciphertext, which the Pigeon app uses for locked-device
  delivery, are not part of this SDK. A host that needs delivery while
  suspended builds those itself, and the extension must never open the vault.

Call `stop()` when the app moves to the background and `start()` when it
becomes active until this is measured.
