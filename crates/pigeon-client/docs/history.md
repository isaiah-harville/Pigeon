# Keep message history

By default your app records every message itself. `pigeon-client` can keep the
history instead, sealed, on this device and in a store that your user's other
devices share. This guide turns it on in Rust. [In Swift](#in-swift) lists the
same calls in `PigeonClientSDK`. The Python package has none of them. Nobody has
audited this yet.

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
- `origin` says whether this device received the message or got it from the store.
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
