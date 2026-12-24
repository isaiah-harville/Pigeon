# Swift quickstart

In this guide, you add `PigeonClientSDK` to an iOS or macOS app, open a user's
vault, record events, and send a message. The code comes from
[`QuickstartTests.swift`](https://github.com/isaiah-harville/Pigeon/blob/main/sdks/swift/Tests/PigeonClientSDKTests/QuickstartTests.swift),
a test that runs these steps against a real relay.

`PigeonClientSDK` wraps [`pigeon-client`](index.md) through UniFFI. It needs
iOS 26 or macOS 26, Swift 6.2, and Apple silicon. The XCFramework has arm64
slices only, for devices, the simulator, and macOS.

## Add the package

1. In Xcode, choose **File > Add Package Dependencies**.
2. Enter `https://github.com/isaiah-harville/Pigeon`.
3. Choose **Up to Next Major Version** from 3.0.0.
4. Add the `PigeonClientSDK` library to your app target. Add `PigeonCloudHistory`
   only if you [keep history in iCloud](icloud-history.md).

In a `Package.swift`, write this instead:

```swift
.package(url: "https://github.com/isaiah-harville/Pigeon", from: "3.0.0")
```

The product is then `.product(name: "PigeonClientSDK", package: "Pigeon")`.

If Xcode finds no version from 3.0.0 on, the first release is not out yet. [Build
the package yourself](#build-the-package-yourself) until then. Versions 1.0.0 to
2.4.0 in the list are old versions of the Pigeon app, and none of them is a Swift package.

Xcode downloads a zip of about 47 MB and checks it against the checksum in the
package. The SDK adds about 12 MB to an arm64 iOS app. Commit your app's
`Package.resolved`, so every build uses the same commit of Pigeon.

An iPhone or iPad app that runs on a Mac with Apple silicon (**Designed for
iPad**) builds with the package too. If you build for any simulator or any Mac
instead of one device, set `ARCHS` to `arm64`.

### Build the package yourself

You need Xcode 26, `rustup`, and `protoc` with `protoc-gen-swift`
(`brew install protobuf swift-protobuf`). From a checkout of the Pigeon
repository, run:

```sh
bash crates/pigeon-ffi/build-xcframework.sh
```

The script builds `sdks/swift/PigeonClientSDKBindings.xcframework` and the
generated Swift bindings. In Xcode, choose **File > Add Package Dependencies**,
click **Add Local**, and select the `sdks/swift` folder.

## Open or create the user's vault

Each user has a storage directory and a passphrase. If your users do not type a
passphrase, `KeychainPassphrase` keeps a random one in the Keychain. On iOS the
item stays on this device and is readable after the first unlock, so the client
can open its vault while the screen is locked. On macOS it goes into the user's
login keychain, which is backed up and migrated with their account.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/QuickstartTests.swift:open"
```

`create` and `open` block while Argon2id stretches the passphrase. Call them off
the main actor. `open` throws `MessagingError.WrongPassphrase` for the wrong
passphrase, and `MessagingError.Busy` when another client has the directory
open.

The system checks each relay's certificate, so a relay works if the device trusts
its root, including a root that the user installed. Pass `relayCaFile`, the path
of a PEM file, only when your relay's certificate chains to a private CA that the
device does not trust. Its roots are added to the system's.

### Backups and new phones

The SDK marks the storage directory, and the wake directory described below, as
excluded from device backups. An old copy of a vault would run its encryption
state backwards, so the client must never open one. After a restore or on a new
phone, the user therefore starts without a vault, and `messagingIdentityExists`
returns `false`. Create a new identity, and tell the user that their contacts
have to add them again.

A vault can still arrive without its passphrase, for example if something other
than a device backup copied the directory. `loadOrCreate` then throws
`KeychainPassphrase.MissingForVault` instead of making a new passphrase that
could never open it. Nothing can recover that vault. Tell the user, delete the
storage directory, and create a new identity.

## Hold the keys yourself

With `KeychainPassphrase`, anyone who can read your app's Keychain after the first
unlock can open the vault. An app that wants Face ID or the passcode in front of
its messages holds the keys itself, with `HostKeyedVault`:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/HostKeyedVaultTests.swift:open"
```

- `KeychainVaultKey` is the key that seals the vault. It is readable only while
  the phone is unlocked, and only after Face ID, Touch ID, or the passcode. On a
  phone with no passcode, it is stored without that question. The first `load`
  after the user sets a passcode moves it behind the question.
- `KeychainIdentity` holds the identity keys. The root key is readable after the
  first unlock since boot, so your extension can drain the mailbox. The others are
  readable only while the phone is unlocked. The SDK gets signatures, never a key.
  To keep the keys elsewhere, write your own `PlatformIdentity`. The client calls it
  while it is busy, so it must not call the client.

None of them syncs or leaves the device. Make these calls off the main actor,
because `load` waits for the user.

**When the phone locks,** an open client keeps working: it has the vault key and
the keys it already read. A call that needs a key it cannot read throws
`MessagingError.KeysUnavailable`, and nothing is used up. After the unlock, call
`keysAvailable()`, then make the call again.

**When iOS launches your app while the phone is locked,** `load` throws
`KeychainKeyError.locked`. Call `BackgroundDelivery.drain()` and leave the client
closed. Make that `BackgroundDelivery` with `init(directory:identity:)`, so the
extension reads the root key itself and no copy is made.

**When the user erases everything,** close the client, then do these in order. If
the app crashes part way, do all of them again, so record that an erase has started
before the first one:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/HostKeyedVaultTests.swift:erase"
```

Call `BackgroundDelivery.disable(applyingTo: nil)` too, if you use it.

### Move an app that already runs the messaging core

`HostKeyedVault.importApp` moves an app that ran `FfiClient` itself. Pass the
app's `PlatformIdentity`, its `CheckpointStore`, and an `AppState` with its
contacts, blocked members, and relays. Before you call it, let the old client hand
over its pending events, record them, and drop it.

The import completes or changes nothing. Its last step replaces the app's
checkpoint with one that no core client opens, so the old code can never run beside
the SDK. If it throws, or the app crashes, and `exists` is still `false`, call it
again with the same arguments. Until then do not create a client or erase
anything: the unfinished vault may hold the only copy. Your message history stays
in your app.

## Record events, then acknowledge them

Call `start()` to connect to the relays. Then read events in a task. It ends when
you close the client.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/QuickstartTests.swift:events"
```

`drainEvents` passes each pending event to `record` and acknowledges it after
`record` returns. Make `record` write to your app's database, keyed by
`event.id`, and skip an id that is already there. The first update is always
`.eventsReady`, so the first drain picks up events left from the last run. [The
event contract](events.md) lists every
event.

## Swap cards and send

Show `cardQrPayload()` as a QR code, and add the code that the other user
scanned. `mutual: true` means both users swapped in person, so each contact
starts verified.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/QuickstartTests.swift:send"
```

Each call that changes state wakes the relay connections, so the message goes
out right away. When Bob's relay stores it, Ada's app records a `.sent` event
with the same `messageId`. When Bob's app records the message, Ada's app
records a `.delivered` event.

If your app has user accounts, add contacts from your own key directory
instead. See [trust levels](trust.md). If a user can have several devices, see [Give
each account several devices](directory.md), or [Link devices without
accounts](linked-devices.md).

To send a message once even if the app crashes, pass your own `id`:
`sendText(memberId:text:id:)`. See
[Send once, even across a crash](events.md#send-once-even-across-a-crash).

## Close the client

`stop()` closes the relay connections and keeps the client open. `close()` ends
it: the relay connections, attachment transfers, and every `updates` stream end,
and the storage directory is free when it returns, so you can open it again at
once. Later calls throw `MessagingError.Closed`. Both wait for work in progress,
so call them off the main actor. Close the client when a user signs out or
switches accounts. Do not rely on releasing the last reference.

## Send and receive attachments

Upload a file first, then send the message that carries it:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveRelayTests.swift:attachment"
```

`uploadGroupAttachment` and `sendGroupMessage` do the same for a group. A
`.message` or `.groupMessage` event lists its `attachments`. `fetchAttachment`
writes one to a path of your choice, never to its `fileName`, which the sender
chose. The path holds the whole file or is left as it was. An attachment's
`pointer` holds the key that opens it, so store it with file protection and never
log an event.

`AttachmentTransfer` is optional. Its `progress` ends when the transfer does,
and `cancel()` makes the call throw `.Cancelled`. The count falls back to 0 when
an upload moves on to another of the contact's relays.

A relay deletes an attachment after 30 days by default, or after three fetches
per reader. A 1:1 attachment counts as 15 readers, enough for every device of both
people, or as one on a relay older than 0.10.1. Once it is deleted,
`fetchAttachment` throws `.Unknown`. It throws `.Refused` for an
attachment on a relay that none of the user's devices or groups use, because
fetching it would show that server the user's network address.

## Send replies, reactions, and notices

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveContentTests.swift:content"
```

`sendGroupMessage` takes `replyTo`, the id of the message it answers, and
`sendGroupReaction` reacts to a group message. The
[event contract](events.md#replies-reactions-and-notices) says what the other
side gets.

## Manage contacts

A `Contact` says where the chat stands. `chatOpen` is false until the contact's
app has answered, and what the user sends waits until then. With
`relationship == .outgoingRequest`, `introductionSent` means that nothing more
can be sent until the contact accepts.

- `makeRequest(memberId:)` turns a contact whom the user scanned in person, and
  who has not scanned them back, into a message request.
- `removeContact(memberId:)` forgets a contact without telling them.
  `block(memberId:name:)` also refuses whatever they send later, and takes the
  member id of anyone, such as a member of a shared group.
- `setPreferredRelay(memberId:relay:)` sends to one of the contact's relays
  first. If it is down, or has not stored a message within 10 seconds, the
  message goes to their other relays too. Without one, a message goes to all of
  them at once.
- `setName` changes the user's own name. Contacts who have an earlier card keep
  the name they have.

A relay can lose a message it took. If `Delivered` does not come, let the user
send it again with `resend`, passing what you recorded: the message id, the
time, and the content. The contact keeps one copy. A message that is still
waiting for a relay, or for the chat to open, is not sent twice. `resend` causes
another `Sent` event, with an id of its own.

## Move a group to another relay

`moveGroup(groupId:relayUrl:)` follows a relay to a new address. Only the owner
can, and only to the same relay, which it recognizes by its coordinator key.

`recoverGroup(groupId:relayUrl:)` moves the group to a different relay when the
old one no longer orders its changes. Any admin can start it, and more than half
of the admins other than the owner must agree, which their devices do without
asking. If there are no such admins, the owner's own device is enough. The old
relay must still pass on messages: if it is gone altogether, make a new group.
Both end with a `.groupChanged` event on every member.

## Show and check relays

`relayStates()` lists each relay the user reads as `.connecting`, `.online`,
`.offline(reason)`, or `.incompatible(minProtocol, maxProtocol)`, and
`groupRelayStates()` does the same per group, with `.registering` while a group
is set up and `.full` when its relay has no room. Read them again on each
`.connectionsChanged` update. The `.status` lines are for logs.

A reason that starts with `certificate refused: ` means that the relay answered
and its certificate was not accepted. Other reasons mean that the relay could not
be reached or did not work. Compare only that prefix, because the rest is text for
a person. `probeRelay` throws `MessagingError.Relay` with a message that follows
the same rule.

An incompatible relay delivers nothing until its operator or your app updates.
Tell the user, and offer to take it off their card with `setRelays`. The client
still reads it as a dropped relay, so you can put it back when its state changes
to `.online`.

`probeRelay(url:)` checks a relay before the user adds it. It names no user.
Call `reconnect()` when the device's network comes back, so the client does not
wait for its next retry, at most 30 seconds later.

## Move to another device

A user can go on as the same person on a new device. Only one of the two may run
afterwards: two copies of the same encryption state would break every chat.

1. Apply what background delivery spooled, for example with
   `disable(applyingTo:)`.
2. Call `exportState()` on the old device. That client disconnects and refuses
   every change from then on, also after a relaunch. `isExported()` tells you at
   launch that a move was under way.
3. Send the bytes to the new device over a channel that encrypts them and proves
   which device is at the other end. Whoever has them can read and send in every
   chat. If your app holds the identity keys, send those too.
4. On the new device, install the keys, then call `importState`. Do not call
   `start` yet.
5. On the old device, call `eraseMessagingStorage`, delete the keys, and confirm
   to the new device, which then starts.

If the move fails before step 5, call `cancelExport()` on the old device and
erase the copy. Message history is yours, so move it yourself if you want it on the new
device.

## Errors

Every throwing call throws `MessagingError`:

| Case | Meaning |
| --- | --- |
| `.WrongPassphrase` | The passphrase or vault key does not open this vault, or a sealed file was changed. |
| `.AlreadyExists` | `create` found an identity in the storage directory. Call `open`. |
| `.NotInitialized` | `open` found no identity in the storage directory. Call `create`. |
| `.Busy` | Another client has this storage directory open. |
| `.Closed` | You closed this client. Open the storage directory again. |
| `.Cancelled` | You cancelled the transfer. |
| `.Exported` | This client's state was exported to another device. `cancelExport` lets it go on here. |
| `.KeysUnavailable` | Your key store cannot be read now, for example because the phone is locked. Nothing was used up. Call again after the unlock. |
| `.Storage(message)` | Reading or writing the vault or a file failed. The change may still have happened. Read the state back, or send again with the same `id`. |
| `.Unknown(message)` | No such contact, group, invite, or request, or an attachment that is no longer available. |
| `.Untrusted(message)` | No pinned key signed this [device list](directory.md#keep-lists-current). |
| `.Outdated(message)` | The client already holds a newer device list for the account. |
| `.Invalid(message)` | A malformed card, link, URL, name, attestation, message id, or attachment. |
| `.Refused(message)` | Not allowed now, because of a group role, a change still in progress, or a full request inbox. Also a vault opened with another identity's keys, or app state that was already imported. |
| `.Relay(message)` | A relay setting or connection problem. |
| `.Core(message)` | The messaging core refused the operation. |

## Background execution on iOS

iOS suspends your app shortly after it leaves the foreground, and the
client's relay connections stop with it. Call `stop()` when the app moves to
the background, and `start()` when it becomes active.

While the app is suspended, it can still receive. Your relay sends a push for
each new message. Your notification service extension then moves the user's
mailbox from the relay into a spool on the device, and the app reads the spool
when it runs again. The extension never opens the vault and never decrypts.
[ADR 0017](../adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)
records the design.

### 1. Run your own relay with your APNs key

Only the holder of your app's APNs key can push to your app, so the Pigeon
relay cannot wake it. Run [`pigeon-relay`](../host-a-relay.md) with your key,
and set `PIGEON_APNS_TOPIC` to your app's bundle ID. Set
`PIGEON_APNS_ALERT_TITLE` and `PIGEON_APNS_ALERT_BODY` to your app's text.
The alert is the same for every message. It never names a sender or a chat.

Create each user with your relay in `relays`, so their card advertises it.
The relay keeps a push token until the client takes it back, Apple reports it
dead, or 90 days pass. The client registers it again each time it connects. One relay pushes to one APNs
host, so a debug build that gets sandbox tokens needs a relay with
`PIGEON_APNS_HOST=api.sandbox.push.apple.com`.

If your own server already sends pushes, it can wake the extension instead.
Any push with `"mutable-content": 1` runs it, and the extension drains on
every push it gets. Your server then decides when to push, for example when
your app tells it that one user messaged another. Your server learns that
from your app, not from the relay. The relay then needs no APNs key, and
your app does not call `setPushToken`.

### 2. Add a notification service extension

Add a Notification Service Extension target to your app, and link
`PigeonClientSDK` to it. Give the app and the extension these capabilities:

- **App Groups**, with one group shared by both. The wake directory lives in
  its container.
- **Keychain Sharing**, with one access group shared by both and nothing
  else. It holds a copy of the user's root seed.
- **Push Notifications**, on the app.

### 3. Subclass `PigeonNotificationService`

Make the extension's principal class a subclass of
`PigeonNotificationService`. Return your app's `BackgroundDelivery` from
`delivery`, and set your own alert text in `alert`.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/BackgroundDeliveryTests.swift:extension"
```

On each push, the extension drains the mailbox for up to 20 seconds, then
shows the alert. It writes each envelope to the spool and syncs it to disk
before it tells the relay to delete it. If iOS ends the extension first, the
alert still shows and the rest stays on the relay.

### 4. Set the push token, then enable

Register for remote notifications. Pass the device token from
`application(_:didRegisterForRemoteNotificationsWithDeviceToken:)` to
`setPushToken`, then call `enable` with the same `BackgroundDelivery` the
extension uses:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveRelayTests.swift:enable"
```

`enable` copies the root seed into the shared Keychain item and writes
`wake.json`: the relays the user advertises, dropped relays that may still hold
mail, the push token, and the relay CA path. Call it again after `setRelays` and after each new token. The client
keeps the token across launches and registers it on each relay the user
advertises when it connects.

`setPushToken(nil)` turns pushes off. A relay that cannot be reached is told
when it is back, also after a relaunch. Before you erase the identity, call
`unregisterPush(budgetMs:)` on the started client instead: it waits for the
relays and returns those that did not confirm. Those stop after 90 days.

### 5. Receive the spool before `start`

Each time the app comes to the foreground, call `receiveSpooled` before
`start()`:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveRelayTests.swift:resume"
```

Spooled messages become events like any other, and `drainEvents` hands them
to your `record`. An entry leaves the spool only after the client has sealed
it. A message that reaches both the spool and a live connection, or that the
app applies twice after a crash, is still one event, and your `record` skips
an id it has already stored.

iOS runs the extension for a push while your app is open too, so call
`receiveSpooled` again when a notification arrives in the foreground, for
example in `userNotificationCenter(_:willPresent:withCompletionHandler:)`.
It is safe while the client is started.

When the user turns background delivery off, call `disable(applyingTo:)`
with the open client. It deletes the seed copy, applies what the spool still
holds, and then deletes the settings and the spool. The extension already
told the relay to delete those messages, so the spool holds the only copy.
If the client cannot apply every entry yet, `disable` throws `Unapplied` and
keeps them; call it again later. Pass `nil` only when you delete the
identity itself.

### 6. Drain from a background task (optional)

A `BGAppRefreshTask` can call `drain()` too. It catches mail that arrived
while a relay had forgotten the token, and its connection registers the
token again. iOS decides when the task runs.

### 7. Launched in the background while the phone is locked

iOS can launch your app in the background before the user unlocks the phone.
If your vault opens then, because its passphrase is in the Keychain at
`afterFirstUnlock` (as with `KeychainPassphrase`), run the client as usual.
If it does not, because the user types the passphrase or it needs Face ID,
do not wait for it. Call `drain()`, which needs only the seed copy, and leave
the client closed. Nothing is decrypted, and the relay deletes an envelope
only after the spool holds it. The app applies the spool after unlock.

The client also writes while the screen is locked, whenever it is running
then. Keep your app's data protection at the iOS default,
`completeUntilFirstUserAuthentication`, for the storage directory and the
wake directory. With `complete`, every write fails while the phone is
locked, and a write that fails is a message the client cannot take.

### What an attacker gains

`enable` keeps a copy of the root seed outside the vault. The item stays on
this device, never syncs, and is readable after the first unlock since boot.
Someone who can read your app's Keychain on a phone that has been unlocked
since boot can then do two things:

- Sign in to the user's mailbox on their relays, and drain it. That deletes
  ciphertext the user has not received yet. They still cannot read it.
- Sign as the user's root identity, for example to pose as them to a new
  contact.

They do not get history, MLS keys, or contacts, which stay in the vault. If
you use `KeychainPassphrase`, the same reader can already read the passphrase
and open the vault, so the copy adds nothing new. If users type their
passphrase, background delivery gives up its protection for the root key.
Offer it as a choice.

Your relay learns which device token belongs to which mailbox, and when mail
arrives. Apple sees when your app gets a push. Neither sees content.

### What it does not do yet

- A group message alone does not wake the app. The group relay keeps it, and
  the app reads it after `start()`.
- A relay the user dropped keeps the push token while the client still reads
  it, so mail there wakes the app, and is asked to forget it at the end. If it
  does not answer within 5 seconds, or stays unreachable for 30 days, it keeps
  the token until APNs reports it invalid or 90 days after it was last
  registered.
- The extension's memory use on a device is not measured. iOS ends an
  extension that uses more than about 24 MB.
