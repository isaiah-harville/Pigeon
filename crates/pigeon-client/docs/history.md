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
| Keep a chat out of history | `Client::set_ephemeral`, which tells the contact too |

With history on, the client itself refuses an edit or a delete that the
[rules](events.md#edits-and-deletes) do not allow.

Declining or blocking someone leaves their messages in history. Call `clear` if
your app removes the chat.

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
with [a signed device list](directory.md).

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

| To | Call |
| --- | --- |
| Show chats | `historyConversations`, `historyMessages`, `historyMessage`, `searchHistory` |
| Show names and people | `historyGroupName`, `historyContacts` |
| Find where the user stopped reading | `historyReadUpToMs` |
| Delete | `deleteHistoryMessage`, `clearHistory`, `deleteAllHistory` |
| Keep files | `keepHistoryAttachment`, `fetchHistoryAttachment` |
| Exchange entries with the store | `syncHistory` |
| Get old messages from an older device | `askForOldMessages`, `historyCodes` |
| Send them to a new one | `pendingApprovals`, `approveHistory`, `declineHistory` |
| Show how far that is | `historyTransfers` |
| Replace the history key | `rotateHistoryKey` |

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
