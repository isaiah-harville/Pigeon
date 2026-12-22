# The app on the SDK

What unit A1 of [the embedding SDK plan](embedding-sdk-plan.md) has to do so that
the Pigeon app runs on `PigeonClientSDK`. H1 settled the keys and the import
([ADR 0022](../adr/0022-a-host-may-hold-the-vault-key-and-the-identity-keys.md)).
This lists each app behavior the SDK lacks and what happens to it.

Line numbers are from commit `318bf484`. App paths are under
`apps/ios/Pigeon/`; `SM+X` is `Core/Session/SessionManager+X.swift`. SDK paths are
under `crates/pigeon-client/src/`, or `crates/pigeon-ffi/src/sdk/` where they start
with `sdk/`.

## Gaps

### 1:1 chats

| Behavior | App | SDK today | A1 |
| --- | --- | --- | --- |
| Send a reaction | `SM+Reactions.swift:6` | No call | Done in 0.13.0 |
| A received reaction's target | `SM+DirectCore.swift:113` | A line of text without the target (`client/events.rs:249`) | Done in 0.13.0 |
| Reply quote | `SM+DirectCore.swift:43` | Always sent empty (`client/send.rs:77`), not in the event | Done in 0.13.0. The SDK cuts a quote to one line of 80 characters both ways, as the app does |
| Sender timestamp | `SM+DirectCore.swift:42` | Sent (`client/send.rs:78`), not reported | Done in 0.13.0: `sent_at_ms`, never later than now. The core reports none for a group message |
| Send a link preview | `Core/Session/SessionManager.swift:200` | Receives only (`client/send.rs:80`) | Done in 0.13.0. The app keeps the fetch (ADR 0013) |
| Ephemeral chats | `Core/Session/SessionManager.swift:276` | Received and dropped (`client/events.rs:269`) | Done in 0.13.0. The app keeps the memory-only history |
| Screenshot notice | `SM+Messaging.swift:30` | Received as text (`client/events.rs:257`) | Done in 0.13.0 |
| Relay recommendation | `SM+MessageRequests.swift:74` | Received as text (`client/events.rs:260`) | Done in 0.13.0. The app keeps its rule that a user shares only a relay they use |
| A contact's relay change | Silent (`SM+RelayMove.swift:89`) | Applied, plus a line of text (`client/relays.rs:178`) | Done in 0.13.0. The app ignores `ContactRelaysChanged` |
| Resend after a relay took it | `SM+Delivery.swift:59` | Repeating an id does nothing (`client/send.rs:69`) | Done in 0.15.0: `resend`. The app passes what it recorded, and applies the second `Sent` |
| Attachments on a first request | `SM+Attachments.swift:34` | Refused (`client/send.rs:56`) | Drop. The rule protects the recipient |
| Text limits | 64 KiB in groups (`SM+GroupMessaging.swift:5`) | Trimmed, 32 KiB (`client/send.rs:202`) | Take the SDK's rule |

### Contacts and requests

| Behavior | App | SDK today | A1 |
| --- | --- | --- | --- |
| Remove an accepted contact | `SM+UI.swift:315` | Decline or block only (`client/contacts.rs:61`) | Done in 0.15.0: `removeContact` |
| Block a group member who is not a contact | `SM+Blocking.swift:18` | Needs a contact (`sdk/contacts.rs:84`) | Done in 0.15.0: `block` takes any member id |
| Change the user's own name | `SM+UI.swift:207` | Fixed at `create` | Done in 0.15.0: `setName` |
| Turn a scanned contact into a request | `SM+MessageRequests.swift:16` | No call | Done in 0.15.0: `makeRequest`. The app keeps its check that the chat is empty |
| Chat open, introduction sent | `SM+Delivery.swift:128` | Not on `Contact` (`sdk/types.rs:43`) | Done in 0.15.0: `chatOpen` and `introductionSent` |
| Request expiry after 7 days | `SM+MessageRequests.swift:7` | None | Keep in the app, over `declineRequest` |
| Silent senders' 10-minute expiry | `SM+MessageRequests.swift:6` | Listed on their first message only | Drop. The core evicts them |
| Preferred relay per contact | `SM+UI.swift:226` | None | Done in 0.15.0: `setPreferredRelay`. The preferred relay goes first, and the others get what it does not take. The app shows the choice but sends to every relay on the card whatever it is. `ImportedContact` carries it |

### Groups

| Behavior | App | SDK today | A1 |
| --- | --- | --- | --- |
| Batched delivery receipts | `SM+GroupAcknowledgements.swift:9` | Never flushed on a timer, so others' counts stall | Done in 0.12.0, on the app's schedule, and only for messages the host acknowledged |
| Delivery counts | `Core/Session/GroupEventReducer.swift:82` | Dropped (`client/group.rs:352`) | Done in 0.12.0: `GroupDelivered`. A message starts as sending, and `Sent` says the relay has it, as in a 1:1 chat |
| Reply target | `SM+GroupMessaging.swift:48` | Always empty (`client/group.rs:178`) | Done in 0.13.0 |
| Reaction target, and sending one | `SM+GroupReactions.swift:9` | Sent from Rust only; target dropped (`client/group.rs:323`) | Done in 0.13.0 |
| Move a group to another relay | `SM+GroupRecovery.swift:50` | Received only (`client/group.rs:373`) | Done in 0.15.0: `moveGroup` |
| Recover a group on another relay | `SM+GroupRecovery.swift:15` | No call | Done in 0.15.0: `recoverGroup`. In the app it never finished: the core signed the new relay's challenge as if it came from the old one (fixed in `pigeon-core` 0.8.1) |
| "Relay full" and "Registering" | `SM+GroupRelayCapacity.swift:5` | A status line (`group_relay/session.rs:338`) | Done in 0.16.0: `groupRelayStates` |
| Expire invites and joins | `SM+GroupInvites.swift:65` | Never refreshed (`client/invite.rs:284`) | Done in 0.12.0, at open and while connected |
| Read receipts for a former member's message | `SM+ReadReceipts.swift:53` | One fails the whole batch (`client/changes.rs:176`) | Done in 0.12.0: left out, because a former member cannot read it |
| Members named by root key in history | `Core/Session/GroupConversation.swift:55` | Member ids | Migrate the app's history |

### Relays, push, and the connection

| Behavior | App | SDK today | A1 |
| --- | --- | --- | --- |
| Unregister push, kept across relaunch | `Core/Transport/PushRegistrations.swift:9` | No frame (`relay/wire.rs:35`); token in memory only | Done in 0.16.0: the client keeps the token, and tells each relay to forget the old one. `unregisterPush` waits for that, for Clean Slate |
| Link state per relay | `Core/Transport/RelayTransport.swift:15` | English status lines (`sdk/types.rs:120`) | Done in 0.16.0: `relayStates` and `.connectionsChanged` |
| Leave an incompatible relay off the card | `SM+RelayMove.swift:9` | Keeps advertising it | Done in 0.16.0: `.incompatible`. The app keeps its own list and passes `setRelays` the relays that work |
| Relay version check and ping | `Core/Transport/RelayPinger.swift:51` | Private (`relay/socket.rs:57`) | Done in 0.16.0: `probeRelay`. It reports the protocol, not the relay's version |
| Reconnect when the network returns | `Core/Transport/RelayTransport+Delivery.swift:27` | Backoff up to 30 s | Done in 0.16.0: `reconnect` |
| Connectivity off | `SM+Relays.swift:36` | `stop()`, but transfers and `createGroup` still connect | Keep in the app: gate those calls and the extension |
| A contact's relay reachable (green dot) | `Core/Transport/RelayTransport.swift:117` | None | Dropped, and gone from the app since 2.5.3. It showed contacts' relays the user's address |
| Relay behind a root the user installed | `URLSession` accepts it | WebPKI roots and `relay_ca_file` only (`tls.rs:27`) | Done in 0.17.0: the system checks the certificate. A reason that starts with `certificate refused: ` is the app's "Certificate refused" |
| Classical relay TLS | `URLSession` accepts it | `X25519MLKEM768` only (`tls.rs:52`) | Take the SDK's rule and announce it |

### Attachments and lifecycle

| Behavior | App | SDK today | A1 |
| --- | --- | --- | --- |
| Transfer progress | `Core/Media/AttachmentTransfers.swift:9` | None (`sdk/attachments.rs:103`) | Done in 0.16.0: `AttachmentTransfer.progress`, a stream as for updates |
| Cancel a transfer | `Core/Media/AttachmentTransfers.swift:36` | Only `close` ends it | Done in 0.16.0: `AttachmentTransfer.cancel` |
| Phone-to-phone move | `SM+IdentityMove.swift:9` | No export | Done in 0.16.0: `exportState` freezes the old client, also across a relaunch, and `importState` makes the new one. The app keeps the channel and moves the Keychain items |
| Locked cold launch | Buffers in memory (`Core/Session/LockedInbox.swift`) | `drain()` into the spool | Drop `LockedInbox`; alert once if anything was spooled |
| Local chats from 2.4 | `SM+LocalChats.swift:14` | None | Run once before the import, then drop |

## Not gaps

- The safety number, the 50-request cap, introduction limits, and the edit and
  delete checks are the core's, so both have them.
- 1:1 relay moves, dropped relays, and `cardIssuedAt` exist in the SDK, and the
  import carries them.
- An envelope applied before the switch is recognized after it: both sides name
  its command by the same digest.
- An event the app had recorded but not acked comes back with the same id.
- Typing and read-receipt pacing, mute, pin, archive, search, banners, and
  diagnostics are the app's own.

H1 closed three more: a card names the first four relays when a user reads more,
the wake settings list dropped relays so the extension drains them too, and an
import keeps relays that only hold attachments.

## Splitting A1

Only one step changes which engine runs. Each PR leaves the app shippable.
All eight steps are done.

1. `fix(client)`: flush group receipts on a timer and report delivery counts, refresh
   invites, and skip former members in read receipts.
2. `feat(sdk)`: typed message content: replies, timestamps, previews, reactions,
   screenshot notices, ephemeral chats, and recommendations. It
   replaces the `Activity` text lines.
3. `feat(sdk)`: contacts and groups: remove, rename yourself, block by member id,
   request from a contact, contact flags, resend, preferred relay, group relay
   move and recovery.
4. `feat(sdk)`: connections and transfers: typed relay state, probe, reconnect,
   push unregister, progress, cancel, and the state export for a phone move.
5. `build(app)`: link the SDK's XCFramework only. It exports the old `FfiClient`
   too, so the old engine still runs. Done in app 2.5.5.
6. `refactor(app)`: history. Reducers take an event type the app owns, members are
   named by member id, and the silent-sender code goes. Done in app 2.5.6.
7. `refactor(app)`: the switch. On the first unlock, with no relay open:
    1. Run the old engine once. Absorb its events, move local chats, save history.
    2. Drop it, and call `HostKeyedVault.importApp`.
    3. Start the SDK client.

    A crash before the import completes repeats it. `exists` says which engine to
    open. Clean Slate and the phone move switch in the same PR, because both read
    the old checkpoint. It deletes most of `Core/Transport`, the core and delivery
    parts of `Core/Session`, `LockedInbox`, and the Swift drainer and spool.
    Done in app 2.6.0. An
    envelope already in the app's spool moves to the SDK's after the import.
8. `refactor`: delete the transports, and what only they used in `PigeonFFI` and
   `pigeon-ffi`. Done in app 2.6.1. What an update from before 2.6.0 needs stays, for
   as many releases as people may skip: `CoreCheckpointStore`, `EngineHandover`,
   `FfiClient` with `execute` and `snapshot`, the group events in `PigeonFFI`,
   `EarlierSpool`, `DroppedRelays`, and `PushRegistrations`. Once the import is
   final, the app deletes the old spool and any temporary file from a save that was
   killed, because that file is a sealed copy of the old core's keys. The old
   checkpoint file stays. It holds only a marker, which makes an older app refuse to
   start over.

The SDK keeps chats apart since `pigeon-client` 0.14.0, so a send takes 13 to 18 ms
with 50 chats or 200. An import reads the app's checkpoint in one piece and takes
it apart before it retires the app's copy. With 200 chats that took 0.7 s on an M5
Pro, once. An iPhone will take longer, and that is unmeasured, so show progress
and don't import on the main actor.

## What the app must do differently

- **History.** Record each event before `ack`, keyed by its id. Handle a second
  `Sent` for a message sent again. Record the user's own reactions, group
  texts, and system lines when sending: no event echoes them.
- **Ids.** Send with an id the app stored first, so a crash between the two sends
  nothing twice. Compare UUIDs without regard to case. A group text's id is the
  one the call returns.
- **Requests.** Do not offer attachments on a first request. Use
  `introductionSent` to disable the composer, and keep the 7-day expiry with
  `declineRequest`.
- **Relays.** Keep the user's own relay list. Pass `setRelays` the ones that are
  on and compatible, and call it again when `relayStates` changes. Call
  `reconnect` when the network returns.
- **Connectivity off.** Call `stop`, and also hold back uploads, fetches,
  `createGroup`, `moveGroup`, `recoverGroup`, and `probeRelay`, which connect on
  their own. Turn off background delivery.
- **Push.** After the import, pass `setPushToken` any token still waiting to be
  taken back, and then the current one. For Clean Slate, call `unregisterPush`
  first, then `eraseMessagingStorage`.
- **Phone move.** Call `disable(applyingTo:)` on background delivery, then
  `exportState`, and send its bytes in place of the checkpoint and contacts. The
  channel, the staging, the retirement receipt, and the Keychain seeds stay the
  app's. The new phone calls `importState` when it activates. The archive needs
  a new format version, so the new phone must run the new app. It still takes the
  format an older phone sends.
- **Ephemeral chats.** Keep the messages in memory, and `ack` them as usual.

## Checks on a real iPhone

- Face ID and passcode prompts for `KeychainVaultKey`, and the move after a
  passcode is set.
- A locked cold launch, and a push while the phone is locked, reading the root key
  from the shared access group.
- The extension's memory use while it drains.
- An update from the released app, with chats and groups, through the import.
