# Keep history in iCloud

Your user signs in on a new iPhone, iPad, or Mac with the same Apple Account, and
their old messages are there. This guide turns that on with `PigeonCloudHistory`, a
second library in the Swift package.

The SDK seals each entry on the device and puts it in the user's private CloudKit
database. The key stays in iCloud Keychain. Neither Apple nor your server gets
readable text or the key. Nobody has audited this yet, and it has not run on
real devices yet. Try the [two-device checklist](#check-it-on-two-devices) before
you ship it.

Read [Keep message history](history.md#in-swift) first. It says how to show, search,
and delete messages. The code below is from
[`CloudHistoryGuide.swift`](https://github.com/isaiah-harville/Pigeon/blob/main/sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift).

## Set up your app

An app that does not add `PigeonCloudHistory` needs none of this.

1. Add the `PigeonCloudHistory` library to your app target.
2. In **Signing & Capabilities**, add **iCloud**, turn on **CloudKit**, and create a
   container for the history alone, such as `iCloud.com.example.messages`. Don't
   reuse the container that holds your app's own data.
3. Add **Push Notifications**, and **Background Modes** with **Remote notifications**.
4. Add **Keychain Sharing** if the user's devices run apps with different bundle ids,
   such as a separate Mac app. Pass the shared group as `accessGroup` to
   `CloudHistoryKeys`. A native Mac app needs this capability in any case.

Xcode writes these entitlements:

| Entitlement | Value |
| --- | --- |
| `com.apple.developer.icloud-services` | `CloudKit` |
| `com.apple.developer.icloud-container-identifiers` | Your container |
| `aps-environment` | `development` or `production` |
| `keychain-access-groups` | Your shared group, if you have one |

**Before you release, deploy the schema.** CloudKit creates the record types when a
development build first saves them. App Store builds use the production
environment, where
[they must be deployed first](https://developer.apple.com/documentation/cloudkit/deploying-an-icloud-container-s-schema).
Sync a message, an attachment, and a [recovery key](#add-a-recovery-key) in
development. Then choose **Deploy Schema Changes** in the CloudKit Console and check that
`PigeonHistoryEntry`, `PigeonHistoryMedia`, and `PigeonHistoryRecovery` are all listed. No
index is needed. An app that has shipped without the third must deploy again before it
offers a recovery key.

## Turn it on

Do this each time you open the client, before you read events:

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:open"
```

`account` is your own name for the signed-in user, and it must be the same on all of
their devices. It keeps two of your accounts on one Apple Account apart. Use a
random id if you have one. The SDK stores a hash, and someone who can read the
zone names could confirm a guessed email address or phone number.

## Sync

**Nothing syncs by itself.** The SDK runs no background task. Your app calls
`syncHistory` at three moments:

1. **When it opens or returns to the foreground.** Never skip this one. It is how the
   app catches up after a push that did not arrive.
2. **When a silent push says that the history changed.**
3. **After you sent or drained messages.** Wait a few seconds after the last one, so
   that a burst is one sync.

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:sync"
```

For the push, subscribe once and hand over what your app delegate gets:

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:push"
```

Apple [doesn't guarantee these pushes](https://developer.apple.com/documentation/usernotifications/pushing-background-updates-to-your-app).
The system limits how many it delivers, gives your app 30 seconds for each, and
drops them when the user force-quits the app.

Messages pass while a sync runs. Each request to iCloud ends after two minutes at
most, and what it did not finish waits for the next sync.

## Tell the user what is wrong

`syncHistory` does not throw when iCloud cannot help. It returns a state, and the app
goes on with new messages:

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:state"
```

- **`waitingForKeys`** is normal on a new device until iCloud Keychain delivers the
  key. If it stays, iCloud Keychain is probably off. Apple has no API that says
  so. The device never makes a weaker copy. It keeps its new messages only.
- **`busy`** and **`unavailable`** need no message. Sync again later.

Two states wait for the user's choice. Until then nothing is uploaded:

- **`otherAccount`**: the device is signed in to another Apple Account. Also after a
  relaunch, no entry goes to the new account.
- **`erased`**: the user deleted the history in iCloud settings, or reset their
  encrypted data. This device still has its copy. Apple
  [says to ask](https://developer.apple.com/documentation/cloudkit/encrypting-user-data).

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:choice"
```

An account can change while your app runs, so sync then too:

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:account"
```

## Turn it off

Ask the user two things apart: whether to stop syncing, and whether to delete the copy in
iCloud, which their other devices share.

```swift
--8<-- "sdks/swift/Tests/PigeonCloudHistoryTests/CloudHistoryGuide.swift:stop"
```

`emptyHistoryStore` deletes every message and file from iCloud and turns off the recovery key. A
notice of the closed key stays, with an id and a date. Each device keeps what it holds, but a
photo that no device had downloaded is gone. Three things to handle:

- **It can fail**, for example without a network. Part of the copy may be left, so say so and
  call it again.
- **Choose `.thisDevice` right after.** The next `syncHistory` would upload everything again.
- **The user's other devices go on syncing** until they turn it off there too. They upload only
  what they record from then on.

## Add a recovery key

iCloud Keychain can be lost too, and it needs an Apple device.
[A recovery key](history.md#give-the-user-a-recovery-key) opens the same history without
it. `CloudHistoryStore` already keeps what that needs, in a second record zone, so there is
nothing more to set up. The user still needs the Apple Account that holds the data.

## What Apple can see

| Apple sees | Apple does not see |
| --- | --- |
| Which iCloud user has history in your container | Text, names, chats, and message ids |
| How many entries there are, and their padded sizes | Who wrote to whom |
| When each was saved, replaced, or deleted | Whether an entry is a message, an edit, or a deletion |
| Which key id each entry has | The key |
| How many pieces of attachments there are, and their sizes | File names and types |
| That the user has a recovery key, and when each device last backed up under it | The recovery key |

This holds with or without
[Advanced Data Protection](https://support.apple.com/en-us/102651). iCloud Keychain is
[end-to-end encrypted either way](https://support.apple.com/guide/security/sec973254c5f/web).
The SDK does its own sealing because CloudKit's encrypted fields are not, unless the
user turns that on.

**Whoever controls a device in the user's iCloud Keychain can read the history.** When
the user removes a device from your app, call `rotateHistoryKey`, and tell them to
remove it from their Apple Account as well. Until they do, it also gets the new key.

If the user deletes the history in iCloud settings, attachments that a device had not
downloaded are gone.

## Check it on two devices

Use two devices with one Apple Account, iCloud Keychain on, and a development build.

1. Send and receive messages and a photo on device A. Sync. Install the app on
   device B and sign in. The old messages and the photo appear.
2. On B, sync right after the install. Note how long `waitingForKeys` lasts.
3. Delete a message on B while A is closed. Open A. The message goes.
4. Lock A. Send a message from B. Unlock A without opening the app. Check whether the
   push made it sync.
5. Force-quit A, change something on B, then open A. It catches up without a push.
6. Turn off iCloud Keychain on B, erase the app, and install it again. B shows
   `waitingForKeys` and new messages only.
7. Sign B in to another Apple Account. B shows `otherAccount`, also after a relaunch.
   The CloudKit Console shows no record for that account.
8. In iCloud settings on A, delete the app's iCloud data. Both devices show `erased`,
   and nothing returns until you choose. Try both choices.
9. Delete all history on A. B is empty after its next sync.
10. Turn on airplane mode in the middle of a first sync. Turn it off and sync again.
    Nothing is missing or doubled.
11. Repeat step 1 with a Mac: the iPad app on Apple silicon, and a native Mac app if you
    have one.
12. In the CloudKit Console, open some records. You find no readable text. Turn on
    Advanced Data Protection and repeat step 1.
13. Make a recovery key on A. Turn off iCloud Keychain on B, install the app again, and
    restore with the key. The old messages appear.
14. Repeat step 1 with a TestFlight build after you deploy the schema.
