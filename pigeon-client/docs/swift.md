# Swift quickstart

In this guide, you add `PigeonClientSDK` to an iOS or macOS app, open a user's
vault, record events, and send a message. The code comes from
[`QuickstartTests.swift`](https://github.com/isaiah-harville/Pigeon/blob/main/Pigeon/PigeonClientSDK/Tests/PigeonClientSDKTests/QuickstartTests.swift),
a test that runs these steps against a real relay.

`PigeonClientSDK` wraps [`pigeon-client`](index.md) through UniFFI. It needs
iOS 26 or macOS 26, Swift 6.2, and Apple silicon. The XCFramework has arm64
slices only, for devices, the simulator, and macOS.

## Add the package

The SDK has no published binary release yet. Build it from a checkout of the
Pigeon repository. You need Xcode 26, `rustup`, and `protoc` with
`protoc-gen-swift` (`brew install protobuf swift-protobuf`).

```sh
bash pigeon-ffi/build-xcframework.sh --sdk
```

The script builds `Pigeon/PigeonClientSDK/PigeonClientSDKBindings.xcframework`
and the generated Swift bindings. It builds with the size-tuned `sdk` Cargo
profile, so the SDK adds about 6.8 MB to an arm64 iOS app.

In Xcode, choose **File > Add Package Dependencies**, click **Add Local**, and
select the `Pigeon/PigeonClientSDK` folder. Then add the `PigeonClientSDK`
library to your app target.

After the first SDK release, add the package by URL instead.
[Releases and versions](../RELEASING.md#embedding-sdk) describes the release
package.

## Open or create the user's vault

Each user has a storage directory and a passphrase. If your users do not type a
passphrase, `KeychainPassphrase` keeps a random one in the Keychain. The item
stays on this device and is readable after the first unlock, so the client can
open its vault while the screen is locked.

```swift
--8<-- "Pigeon/PigeonClientSDK/Tests/PigeonClientSDKTests/QuickstartTests.swift:open"
```

`create` and `open` block while Argon2id stretches the passphrase. Call them off
the main actor. `open` throws `MessagingError.WrongPassphrase` for the wrong
passphrase, and `MessagingError.Busy` when another client has the directory
open. Pass `relayCA`, the path of a PEM file, only when your relay's
certificate chains to a private CA.

## Record events, then acknowledge them

Call `start()` to connect to the relays. Then read events in a task that lives
as long as the client.

```swift
--8<-- "Pigeon/PigeonClientSDK/Tests/PigeonClientSDKTests/QuickstartTests.swift:events"
```

`drainEvents` passes each pending event to `record` and acknowledges it after
`record` returns. Make `record` write to your app's database, keyed by
`event.id`, and skip an id that is already there. The first drain picks up
events left from the last run. [The event contract](events.md) lists every
event.

## Swap cards and send

Show `cardQrPayload()` as a QR code, and add the code that the other user
scanned. `mutual: true` means both users swapped in person, so each contact
starts verified.

```swift
--8<-- "Pigeon/PigeonClientSDK/Tests/PigeonClientSDKTests/QuickstartTests.swift:send"
```

Each call that changes state wakes the relay connections, so the message goes
out right away. When Bob's relay stores it, Ada's app records a `.sent` event
with the same `messageId`. When Bob's app records the message, Ada's app
records a `.delivered` event.

If your app has user accounts, add contacts from your own key directory
instead. See [trust levels](trust.md).

## What the Swift SDK does not have yet

The SDK sends and reports edits, deletes for everyone, read receipts, and
typing, as the [event contract](events.md#edits-and-deletes) describes. Its
1:1 methods take a member id where Rust takes a `Contact`. It does not yet
have these parts of `pigeon-client`:

- Attachments. `sendText` and `sendGroupText` send text only, and the
  `.message` and `.groupMessage` events leave out received attachments.
- Group reactions. Rust has `send_group_reaction`.
- `isBlocked`. Look for the member id in `blocked()` instead.

## Errors

Every throwing call throws `MessagingError`:

| Case | Meaning |
| --- | --- |
| `.WrongPassphrase` | The passphrase does not open this vault, or a sealed file was changed. |
| `.AlreadyExists` | `create` found an identity in the storage directory. Call `open`. |
| `.NotInitialized` | `open` found no identity in the storage directory. Call `create`. |
| `.Busy` | Another client has this storage directory open. |
| `.Storage(message)` | A vault read or write failed, so the change did not persist. |
| `.Unknown(message)` | No such contact, group, invite, request, or event. |
| `.Invalid(message)` | A malformed card, link, URL, name, or attestation. |
| `.Refused(message)` | Not allowed now, because of a group role, a change still in progress, or a full request inbox. |
| `.Relay(message)` | A relay setting or connection problem. |
| `.Core(message)` | The messaging core refused the operation. |

## Background execution on iOS

The relay connections run on two threads inside the client. iOS suspends your
app shortly after it leaves the foreground, and those threads and their
connections stop with it. This SDK has not been tested on a device in the
background.

- While the app is suspended, nothing is sent or received. Queued messages stay
  sealed in the vault, and relays hold incoming messages until the app runs
  again.
- Call `stop()` when the app moves to the background, and `start()` when it
  becomes active.
- Push wake-ups and a notification service extension are not part of this SDK.
  If you build an extension, it must never open the vault.
