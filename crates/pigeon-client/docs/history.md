# Keep message history

By default your app records every message itself. `pigeon-client` can keep the
history instead, sealed, on this device and in a store that your user's other
devices share. This guide turns it on in Rust. [In Swift](#in-swift) lists the
same calls in `PigeonClientSDK`. The Python package has them too, in snake case, such
as `use_history` and `history_messages`. Nobody has audited this yet.

[Old messages on a new device](../design/multi-device-history.md) explains the
format and what a hostile store can do. The code below is from
[`crates/pigeon-client/examples/history.rs`](https://github.com/isaiah-harville/Pigeon/blob/main/crates/pigeon-client/examples/history.rs).

## Turn it on

1. Turn on the `history` feature. It links SQLite.

   ```toml
   pigeon-client = { git = "https://github.com/isaiah-harville/Pigeon", rev = "<commit>", features = ["history"] }
   ```

2. Call `use_history` each time you open the client, before you read events.

   ```rust
   --8<-- "crates/pigeon-client/examples/history.rs:open"
   ```

`HistoryOption::Local` keeps history in the vault directory. The default,
`HistoryOption::None`, writes nothing.

Keep draining events as [the event contract](events.md) says. A message is in
history before `next_event` returns it, so you don't store it. You still get
delivery receipts, read receipts, and typing only as events. History does not
hold them.

## Show a chat

`history()` reads from the sealed database and returns plaintext in memory. Don't
write it anywhere. `HistoryMessage` implements no serialization trait, so a
database call with one does not compile.

```rust
--8<-- "crates/pigeon-client/examples/history.rs:chats"
```

- `mine` says whether your user sent the message, from any of their devices, in 1:1
  chats and in groups of people. Any of a person's devices can edit or delete what
  another sent.
- `origin` says whether this device received the message, got it from the store, or got
  it from [another device](#send-old-messages-to-a-new-device). Mark the last kind,
  because only that device vouches for it.
- `HistoryBody::Deleted` means that the sender deleted it for everyone.
- A blocked member's group messages are in history. Check `is_blocked` when you
  show one.

`search` returns what it found and a `next` position. Call it again with `next`
until it is `None`. One call can find nothing and still have more to search.

## Delete

| Your user wants to | Call |
| --- | --- |
| Remove a message from their own devices | `history_mut()`, then `delete_for_me` |
| Clear a chat | `clear` |
| Delete a message for everyone | `Client::delete_for_everyone`, or `delete_group_message_for_everyone` |
| Delete all history | `delete_all`, then `sync_history` |
| Delete only the shared store's copy | `client::empty_history_store`, then `use_history` with `Local` |
| Keep a chat out of history | `Client::set_ephemeral`, which tells the contact too |

With history on, the client itself refuses an edit or a delete that the
[rules](events.md#edits-and-deletes) do not allow.

Declining or blocking someone leaves their messages in history. Call `clear` if
your app removes the chat.

## File your own notes

History keeps what people sent. Your app also shows things that only this device knows:
whether a message was delivered, a message that waits for its upload, a line such as
"You accepted the request". File each as a `HistoryNote`: bytes under a chat and an id of
your choice.

- `change_notes(put, deleted)` writes and deletes notes, all or nothing.
- `notes()` returns every note.

The client seals notes in the same database, never reads them, and never shares them with
the store or another device. `clear` deletes a chat's notes and `delete_all` deletes every
note. After `delete_for_me`, delete the message's note yourself.

A note is written to disk even in an ephemeral chat. Don't file one there.

## Take over your app's own history

An app that kept its own messages can hand them over once:

1. Call `use_history`, then `import_messages` with every message, the messages the user
   deleted, the chats that are ephemeral, and your notes. It is one transaction: after a
   crash or an error, history holds all of it or none.
2. Read the messages back and compare them with your copy. A message too large for history
   is left out, so keep it in a note.
3. Only then delete your copy.

If the app stopped before step 3, call `Vault::erase_history` before you open the client
and start again. It deletes the message history in the vault directory and nothing else.

`set_ephemeral` on `History` replaces the list of chats that are ephemeral. The client
follows `Client::set_ephemeral` and what contacts send. Call it when your app ends an
ephemeral chat in another way, and after `import_state`, before you read events.

## Keep photos and files

A relay deletes attachments after 30 days. After you fetch or send one, hand its
bytes to `keep_attachment`. `open_attachment` gives them back, on any of the user's
devices. Each copy takes its full size on the device.

## Share it with the user's other devices

Implement two traits and pass them in `HistoryOption::Store`:

- `HistoryStore` files sealed entries under names. It sees no message, chat, or
  contact. Its `owner` names the account that it belongs to.
- `HistoryKeys` keeps the history keys. **Whoever gets a history key can read the
  history.** Keep the keys apart from the store, in a place that only the user's own
  devices can read.

Call `client::sync_history` after you open the client, when the store changes, and
after you recorded something. Call it again if `more` is true. If it fails,
everything waits for the next call. A sync takes the client only for short steps,
never while it waits for the store. To let messages through in between, implement
`LendClient` for the type that holds your client's lock.

`waiting_for_keys` means that the store holds entries whose key has not reached
this device. The client makes no new key while it holds none and entries wait.

Two errors need an answer from the user:

- `HistoryError::OtherOwner`: the store now belongs to another account. Nothing was
  read or sent.
- `HistoryStoreError::Erased`: the user deleted the store's data somewhere else.
  Nothing is uploaded again by itself.

If the user wants their old messages in the store, call `restart_history_store`,
then sync. If they want them gone here too, call `delete_all` first.

When one of the user's devices is removed, call `rotate_history_key`. The removed
device keeps what it could already read. If your key store still reaches it, it
also gets the new key.

## Send old messages to a new device

A user who signs in on a new device can get their old messages from a device they
already have. No file changes hands. Both devices need history turned on, and an account
with [a signed device list](directory.md), or [linked devices](linked-devices.md). Linked
devices need no list, so skip each step below that applies one.

1. **On the new device**, call `askForOldMessages` with the device's name and model, after
   you applied the account's list. Say "Open the app on another device to get old
   messages".
2. `HistoryCodeReady` arrives once an older device answered. Show each code from
   `historyCodes`, with the name of the device it belongs to.
3. **On the older device**, `HistoryApprovalWanted` arrives. Show a prompt for each entry of
   `pendingApprovals`.
4. If the user approves, call `approveHistory` with the device and the code that the
   prompt showed. The messages then arrive by themselves while both apps run.

In Swift, on the new device and then on the older one:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveApprovalTests.swift:ask"
```

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveApprovalTests.swift:approve"
```

In Python:

```python
--8<-- "sdks/python/tests/test_live_approval.py:ask"
```

```python
--8<-- "sdks/python/tests/test_live_approval.py:approve"
```

### What the prompt must say

> **Send old messages to "Sam's iPad"?**
> iPad, added today at 14:02.
> Approve only if this code is on its screen: **4821 7730 1956**
> [Approve] [Not now] [Not mine]

- **Show the code, and ask the user to compare it.** Your server can list a device of
  its own, with any name. The code is what tells it apart from the one in the user's hand.
  Never approve for the user, and never fill in the code from anywhere but the prompt.
- **The name and model are what the new device claims.** Do not present them as checked.
- **Not now** calls `declineHistory`. The device stays in `pendingApprovals`, so offer the
  prompt again in your settings. It also stops a transfer that has begun, but the
  few parts that a relay already has still arrive.
- **Not mine** calls `rejectDevice`, as for [any device](directory.md#show-people-their-devices).
  For a linked device, call `unlinkDevice` instead.
- Doing nothing sends nothing.

Show the prompt when the event arrives, and look at `pendingApprovals` when your app
starts. While `code` is `nil`, the new device has not answered: show no Approve button.
Take a prompt down on `HistoryApprovalClosed`. The device left the list, or the
user answered on another device, which `status` tells.

| `approveHistory` fails with | What to do |
| --- | --- |
| `DeviceListTooOld` | Fetch the user's own list, apply it, and try again. |
| `Refused` | The code changed or the device has gone. Read `pendingApprovals` again. |

### While it runs

- `HistoryTransferred` arrives on both devices after each part, with the number of
  messages so far and `is_finished`. `historyTransfers` gives the same after a restart.
- The code takes one or two minutes to appear, because devices of one person wait before
  they write to each other. Say so on both screens.
- Both devices must be online. Either can restart, and the transfer goes on.
- Only the device where the user tapped sends. If it is lost before it finished,
  the user approves on another one.
- A device that was dropped from the list and signed in again needs a new code and a new
  approval.

The new device gets messages with their edits and reactions, read marks, group names,
and contacts. It does not get ephemeral chats, deleted messages, or history keys.
Photos and files come only while a relay still has them, which is up to 30 days. One
approval sends up to 256 MiB, newest messages first.

Messages that came this way stay out of the new device's history store.

## Give the user a recovery key

A user who loses every device can still get their old messages back, with one key that
they wrote down. Nobody else can: not you, and not whoever runs the storage. You supply
storage that lasts. A relay deletes what it holds after 30 days, so it is no backup.

### Choose where the backup goes

- **The user's devices already share a store and its keys**, as with
  [iCloud](icloud-history.md). Keep `useHistory(keys:store:)`. The recovery key opens
  that same store. `CloudHistoryStore` supports it.
- **They share no keys**, as in most Android, desktop, and Python apps. Call
  `useHistory(backupIn:)` instead (`use_backed_up_history` in Python,
  `HistoryOption::Backup` in Rust). Nothing is sent before the user has a key. The devices do
  not get each other's messages through it.

Either way, your store needs the three calls for *recovery copies*, a few small records for
each user. Keep them for as long as the entries, and for each account apart. A
store on your own server can be this small. In Python:

```python
--8<-- "sdks/python/tests/test_live_recovery.py:store"
```

Your server sees sealed bytes only, but let only the signed-in user read, write, or
delete them. Whoever can write there can delete the backup.

### Turn it on

1. Call `createRecoveryKey` and show the 56 characters once. Ask the user to write
   them down. Turn off screenshots and text suggestions on that screen if you can.
2. Have them type the key back, and pass that to `confirmRecoveryKey`. Until then the key is
   not in use.
3. Call `syncHistory` until `more` is false. `recoveryStatus` then says `on`.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveRecoveryTests.swift:turn-on"
```

```python
--8<-- "sdks/python/tests/test_live_recovery.py:turn-on"
```

**Never store, log, or send the key,** and don't put it on the clipboard. The client keeps no
copy and can't show it again. Say so to the user:

> **Write this key down.** It is the only way to get your messages back if you lose all
> your devices. We can't recover it for you.

Go on calling `syncHistory` as [above](#share-it-with-the-users-other-devices). What was not
synced is not in the backup.

### Restore

On a new device, offer "I have a recovery key" before "Make a recovery key". A second
key made there would be a second backup.

1. Turn history on with the same store.
2. Ask for the key and call `findHistoryBackup`. It changes nothing.
3. **Show the date it returns** and let the user decide. A store can hand out an old
   backup, and this is how the user can tell.
4. Call `restoreHistory`, then `syncHistory` until `more` is false.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveRecoveryTests.swift:restore"
```

```python
--8<-- "sdks/python/tests/test_live_recovery.py:restore"
```

| It fails with | Meaning |
| --- | --- |
| `Invalid` | A typing mistake. The message names it, often with the group of four it is in. |
| `WrongRecoveryKey` | A real key, but not for this backup, or one that was replaced or turned off |
| `Unknown` | The store holds no backup |
| `Refused` | With `useHistory(backupIn:)`, this device has a backup under another key. Turn that off and sync, then restore. If a device that used that key was lost, call `restoreHistory` with that key first. |

The device gets messages, edits, reactions, read marks, group names, contacts, and
[kept files](#keep-photos-and-files). It does not get the user's identity or chats: they
[add people again](#contacts-on-a-new-device), and nobody is trusted because of a backup.
What the user deleted stays deleted. The device then backs up under the same key.

With `useHistory(backupIn:)`, "delete all history" reaches the devices that use the same
recovery key. Sync right after `deleteAllHistory`. If the key was replaced or the backup
turned off before that sync, other devices keep theirs, and what this device never held
stays in the backup.

### Replace it or turn it off

- **The key was lost or seen by someone.** Call `createRecoveryKey` and `confirmRecoveryKey`
  again, then `syncHistory`. The old key opens nothing that is written from then on. **It
  still opens older messages for someone who copied your storage before.**
  With `useHistory(backupIn:)`, first call `restoreHistory` with the old key if the user
  still has it and has lost a device. Messages that only the lost device got are in the
  backup under the old key, and replacing it deletes them.
- **Turn it off** with `turnOffRecovery`, then `syncHistory`. That deletes the backup.
  With shared keys, the entries stay for the user's other devices.
- **A device was removed.** Call `rotateHistoryKey`. The recovery key stays the same. With
  `useHistory(backupIn:)`, call it on every device that is left, because each has a key of
  its own.

`recoveryStatus` says what to show:

| Field | Show |
| --- | --- |
| `phase` is `replacedElsewhere` | "You made a new recovery key on another device. Enter it here." Then `restoreHistory`. |
| `phase` is `turnedOffElsewhere` | The backup is off |
| `needsSync` | The last change has not reached the store, or the backup is not complete yet. A replaced key still works. |
| `backedUpAtMs` | "Backed up on 3 March" |
| `awaitsConfirmation` | A key was shown and never confirmed. Offer to make a new one. |

Devices that share keys follow a new recovery key by themselves. Messages that a device got
[from an older one](#send-old-messages-to-a-new-device) are not in its backup.
[The design](../design/multi-device-history.md#what-a-recovery-key-cannot-do) lists every
limit.

## Move to another device

`Client::export_state` leaves history out. To take it along:

1. Before you export, call `sync_history` until `more` is false.
2. After `import_state` on the new device, call `use_history` with the same store and
   keys, then `sync_history`.
3. Erase the old vault only after that. It holds the only copy of what was not in the
   store.

With `HistoryOption::Local` there is no store, so old messages stay on the old
device.

## Contacts on a new device

`contacts()` lists the people the user's devices knew, with their cards. It adds
nobody and blocks nobody. Your app decides, and should block again each contact
marked `blocked`. Someone your user removed is still listed. History never says that
someone was verified in person.

## In Swift

`PigeonClientSDK` keeps history without a feature to turn on. Choose each time you
open the client:

- `useHistory(option: .thisDevice)` keeps it in the storage directory.
- `useHistory(keys:store:)` also shares it. [Keep history in iCloud](icloud-history.md)
  with the types that the package has for that, or implement `HistoryKeyStore` and
  `HistoryStore` yourself.
- `useHistory(backupIn:)` keeps a backup for [a recovery key](#give-the-user-a-recovery-key).

| To | Call |
| --- | --- |
| Show chats | `historyConversations`, `historyMessages`, `historyMessage`, `searchHistory` |
| Show names and people | `historyGroupName`, `historyContacts` |
| Find where the user stopped reading | `historyReadUpToMs` |
| Delete | `deleteHistoryMessage`, `clearHistory`, `deleteAllHistory` |
| File your own notes | `historyNotes`, `changeHistoryNotes` |
| Take over your app's own history | `importHistory`, `eraseMessageHistory`, `setEphemeralHistoryChats` |
| Keep files | `keepHistoryAttachment`, `fetchHistoryAttachment` |
| Exchange entries with the store | `syncHistory` |
| Empty the store and keep this device's history | `emptyHistoryStore` |
| Get old messages from an older device | `askForOldMessages`, `historyCodes` |
| Send them to a new one | `pendingApprovals`, `approveHistory`, `declineHistory` |
| Show how far that is | `historyTransfers` |
| Replace the history key | `rotateHistoryKey` |
| Back up under a recovery key | `createRecoveryKey`, `confirmRecoveryKey`, `recoveryStatus`, `turnOffRecovery` |
| Restore with it | `findHistoryBackup`, `restoreHistory` |

`syncHistory` throws only for a fault of the client. What the store cannot do is in
`HistorySync.state`, and messages keep working:

| State | Meaning |
| --- | --- |
| `current` | Done, or call again if `more` is true |
| `waitingForKeys` | Entries wait for a key that has not reached this device |
| `locked` | The keys cannot be read while the device is locked |
| `signedOut` | The store has no account |
| `otherAccount` | The store belongs to another account. Ask, then `restartHistoryStore`. |
| `erased` | The user deleted the store's data. Ask, then `restartHistoryStore`. |
| `full` | The store has no room. New messages stay on this device. |
| `busy` | Try again after `retryAfterMs` |
| `unavailable` | Anything else, such as no network |
