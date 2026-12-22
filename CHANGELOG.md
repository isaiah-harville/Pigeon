# Changelog

## [Unreleased]

### For relay operators

- Relay 0.9.0 adds `PIGEON_APNS_ALERT_TITLE` and `PIGEON_APNS_ALERT_BODY`, the text of every push alert. They default to Pigeon's text, so a relay that does not set them sends the same payload as before. An app that embeds `PigeonClientSDK` sets them on its own relay.

- Relay 0.9.1 bounds the replies it holds for clients that do not read them. `PIGEON_RELAY_MAX_OUTBOUND_BYTES` (128 MiB) and `PIGEON_RELAY_MAILBOX_IDLE_SECS` (90) are new; the defaults need no change. State directories and released clients keep working.
- Relay 0.9.2 refuses mail it has no room for instead of dropping mail it accepted, and adds `PIGEON_RELAY_MAX_MAILBOX_BYTES`, `PIGEON_GROUP_MAX_GROUP_BYTES`, and `PIGEON_COORDINATOR_MAX_LOG_BYTES` (64 MiB each). Behind a proxy, set `PIGEON_TRUSTED_PROXY_IP`, or all clients share one source's limits. It now takes CIDR ranges and comma-separated lists, for a proxy whose address changes. For a small container, use the settings in [Host a relay](docs/host-a-relay.md); update first, because older relays refuse to start when a limit is lowered below what they hold.
- Relay 0.10.0 keeps push registrations on disk in `push.sqlite3`, if it has a push gateway, and adds `PIGEON_APNS_TOKEN_TTL_DAYS` (90). Whoever gets the disk or a backup can link a push token to a mailbox, but reads no message. A relay without APNs settings stores none.

### Added

- An app that embeds Pigeon can use everything a Pigeon chat carries, from Rust, Swift, and Python, and exchange it with the Pigeon app: replies, link previews, reactions, screenshot notices, ephemeral chats, and shared relays. `send_message` and `send_group_message` take a reply and a link preview. `send_reaction`, `send_group_reaction`, `send_screenshot_notice`, `set_ephemeral`, and `recommend_relays` are new. `Message` events carry the sender's time. `pigeon-core` 0.7.2, `pigeon-client` 0.13.0, `PigeonClientSDK` 0.13.0, `pigeonwire` 0.13.0.
- An app that embeds `PigeonClientSDK` can hold its own keys ([ADR 0022](docs/adr/0022-a-host-may-hold-the-vault-key-and-the-identity-keys.md)). `KeychainVaultKey` puts the vault behind Face ID or the passcode, and `KeychainIdentity` keeps the identity keys in the Keychain and signs with them, so the SDK never gets one. `HostKeyedVault` opens a client with both. Passphrase vaults work as before. See [Hold the keys yourself](crates/pigeon-client/docs/swift.md#hold-the-keys-yourself). `pigeon-client` 0.11.0, `PigeonClientSDK` 0.11.0, `pigeonwire` 0.11.0.
- `MessagingClient.importApp` moves an app that ran the messaging core itself onto the SDK, with its identity, chats, groups, contacts, and relays. It completes or changes nothing, and the app's old state can never run again. `pigeon-core` 0.7.1 adds `PigeonClient::verify_identity`.
- A new event, `GroupDelivered`, tells an app that embeds Pigeon how many members have a group text it sent. Code that matches every `EventBody` needs a new case. `pigeon-client` 0.12.0, `PigeonClientSDK` 0.12.0, `pigeonwire` 0.12.0.
- `eraseMessagingStorage` deletes a client's vault for a user who starts over.
- A client that embeds Pigeon keeps each chat in a sealed file of its own, so sending or receiving takes the same time however many chats it has. With 200 chats on an M5 Pro, a send went from 111 ms to 15 ms. An existing vault is taken apart by its first change, or while an app is imported, and a crash at any point leaves it whole. **An older client refuses a vault this one has written.** Someone who copies the directory without its key can now count the chats and see when each was last used, but not whose they are. `pigeon-client` 0.14.0, `PigeonClientSDK` 0.14.0, `pigeonwire` 0.14.0, `pigeon-cli` 0.4.9.
- Alerts keep working after the relay restarts ([ADR 0019](docs/adr/0019-the-relay-keeps-push-registrations-on-disk.md)). The relay saves each push registration and deletes it when the app unregisters, when Apple reports the token dead, or 90 days after it was last registered. Before, a restart silenced every phone until its owner opened Pigeon. Abandoned registrations can no longer block new phones. Relay 0.10.0.
- An app that embeds Pigeon and has its own accounts can learn which devices a person uses ([ADR 0018](docs/adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)). The app's server signs a list of each account's devices with ML-DSA-65, and the client checks it: `Client::pin_directory`, `set_account`, `apply_device_list`, and `person`. A device counts only if the list names it and it names the account itself. Older and conflicting lists are refused. A list sends nothing and changes no contact, trust level, or block. Messages still go to one device at a time; sending to every device comes later. Golden lists for the server are in `proto/directory/`. Rust only for now. `pigeon-core` 0.7.0, `pigeon-client` 0.10.0.
- A client that knows its account names it, and the lists it holds, inside each 1:1 message. Released clients ignore this, and a client that was not told its account sends what it sent before. A device refuses a 1:1 message that names another account as its recipient. `pigeon-core` 0.7.0, `PigeonClientSDK` 0.10.0, `pigeonwire` 0.10.0, app 2.5.1. The app and the two packages do not set an account yet, so nothing changes for them.
- A Python package, `pigeonwire`, imported as `pigeon`, for servers, bots, and scripts. It wraps `pigeon-client` through the same UniFFI bindings as the Swift SDK, and adds `updates` and `drain_events` for the event contract. Wheels build for macOS arm64 and Linux x86_64 and arm64; none is published yet. See the [Python quickstart](crates/pigeon-client/docs/python.md). `pigeonwire` 0.5.2.
- An iOS app that embeds `PigeonClientSDK` receives 1:1 messages while iOS suspends it ([ADR 0017](docs/adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)). The app's own relay pushes. Its notification service extension, a subclass of `PigeonNotificationService`, moves the mailbox into a spool on the device without opening the vault, and the app applies the spool with `receiveSpooled` before `start`. Each message is still recorded once. The extension reads a Keychain copy of the root seed, so someone who can read the app's Keychain after first unlock can empty the user's mailbox and sign as them, but cannot read messages. A group message alone does not wake the app yet. `pigeon-client` 0.5.3 adds `Spool`, `Client::receive_spool`, `Client::root_seed`, `Hub::set_push_token`, and `drain_to_spool`. `PigeonClientSDK` 0.5.3 adds `BackgroundDelivery`, `PigeonNotificationService`, and `setPushToken`.
- An app that embeds Pigeon can send and receive attachments from Swift and Python: `upload_attachment`, `upload_group_attachment`, `send_message`, `send_group_message`, and `fetch_attachment`. Message events now list `attachments`. `PigeonClientSDK` 0.8.0, `pigeonwire` 0.8.0.
- `close()` ends an SDK client: its relay connections, transfers, and `updates` streams end, and its storage directory can be opened again as soon as it returns. In Rust, `Hub::stop` waits until every relay task has ended. `pigeon-client` 0.8.0.
- A host can choose the id of a text, a group text, or an edit. Sending again under the same id after a crash sends nothing twice.

### Removed

- The dot at the top of a 1:1 chat is gone, with the line that named your relay. It looked like "this person is online", but it only meant that one of their relays answered. To draw it, the app stayed connected to every contact's relays while it was open, which showed those relays your IP address. Now the app connects to a contact's relay only to send them something, or when you check a relay they recommend. The chat still says when Connectivity is off, when your contact has no relay, and when none of your relays is on. App 2.5.3.
- **Pigeon no longer delivers messages over Bluetooth or local Wi-Fi** ([ADR 0020](docs/adr/0020-pigeon-delivers-only-over-relays.md)). Every message goes over a relay, so Pigeon needs a network. App 2.5.0.
  - A 1:1 chat you had set to **Local** moves to relays the first time you unlock the updated app. The chat says so, and messages that were waiting for someone nearby go to your contact's relays.
  - Your contact's app is told to use relays too. If they run 2.4 or older and set the chat to **Local** again, their messages do not reach you until they switch back or update. Messages an older app had queued for nearby delivery wait until it updates.
  - With every relay off, nobody can reach you. The app says so above your chats and does not turn a relay on for you. If a contact has no relay, the chat says so, and messages wait until they share a new contact link.
  - Pigeon no longer asks for Bluetooth. It asks for the local network only when you move your identity to a new phone.
- `pigeon-mesh` 0.4.0 keeps only the packet and session envelope around relay items, whose bytes are unchanged. Fragmentation, reassembly, routing, and the seen cache are gone.
- `pigeon-core` 0.6.0 drops `mesh_enabled` from `ClientCommand::create_group`, and `local_only` from commands and outbound items. A group keeps the `mesh_enabled` value it has. In `pigeon-client` 0.9.0, `route::Pairwise` has a `relay_url` instead of `links`, and `GroupChange::MeshChanged` is gone, also from `PigeonClientSDK` 0.9.0 and `pigeonwire` 0.9.0. `pigeon-cli` 0.4.6.

### Changed

- **Breaking for apps that embed Pigeon**: the `Activity` and `GroupActivity` events, which were lines of English text, are gone. `Reaction`, `ScreenshotNotice`, `EphemeralChanged`, `RelayRecommendation`, `ContactRelaysChanged`, and `GroupReaction` replace them. In Rust, `send_message` and `send_group_message` take a `Draft`. The terminal client prints what it printed before, and also says when a contact turns an ephemeral chat on or off. `pigeon-client` 0.13.0, `pigeon-cli` 0.4.8, `PigeonClientSDK` 0.13.0, `pigeonwire` 0.13.0.
- The repository has a new layout ([ADR 0021](docs/adr/0021-crates-apps-and-sdks-each-have-a-directory.md)): the Rust crates are in `crates/`, the iOS app is in `apps/ios/`, and the Swift SDK is in `sdks/swift/` beside `sdks/python/`. Package, module, and crate names are the same. An app that adds `PigeonClientSDK` from a checkout must point at `sdks/swift`.
- `pigeon-core` 0.8.0 lets a `StateStore` write only the parts of a checkpoint that changed. A store that writes one object implements `WholeStateStore`, which has the methods `StateStore` had, and gets the same bytes as before. The app does. `Client::import` takes a `WholeStateStore`. App 2.5.4.
- `pigeon-core` 0.7.0 adds `Error::Directory`. Code that matches every `Error` needs a new arm.
- `pigeon-core` 0.5.2 removes `EpochBuffer`, `DeliveryLedger`, `KeyPackagePool`, `select_canonical_candidate`, and `ClientCommand::apply_group_join_request`, which nothing used.
- `pigeon-core` 0.5.0 replaces `Error::FutureEpochBufferFull` with `Error::ClientFull` and adds `Error::GroupBusy`, for a group whose last change is still waiting to be ordered. `Error::may_clear` says whether to keep an input and try it again. `Error::Mls` and `Error::GroupPolicy` now mean the input was refused for good; a signing key that is unavailable, as on a locked device, is `Error::Identity`.
- **Breaking for apps that embed Pigeon**: `MessagingError` gains `KeysUnavailable`. In Rust, `Client::sign_relay_challenge` returns a `Result`, `drain_to_spool` takes `WakeSettings`, and `CliIdentity` is now `SealedIdentity`. `pigeon-client` 0.11.0.
- **Breaking for apps that embed Pigeon** (`pigeon-client` 0.8.0, `PigeonClientSDK` 0.8.0, `pigeonwire` 0.8.0; none is published yet):
  - `nextUpdate` moves from `MessagingClient` to the `UpdateListener` that `listen()` returns, so two listeners no longer take updates from each other. `updates` works as before in Swift and Python, and now starts with `EventsReady`. In Rust, `Hub::new` takes `Updates` instead of a channel sender.
  - `contacts`, `requests`, `blocked`, and `relays` throw, because a closed client has none to give. `MessagingError` gains `Closed`.
  - `ack` of an id that is not pending does nothing, also after reopening. `ClientError::UnknownEvent` is gone.
  - In Rust, `send_message`, `send_group_message`, `edit_text`, and `edit_group_text` take an optional id. `edit_text` accepts empty text, for a message with attachments. `create` checks relay URLs, and `mark_verified` and `rename` refuse an unknown contact, as Swift and Python already did.
  - `KeychainPassphrase.loadOrCreate` takes the storage directory, and throws `MissingForVault` instead of making a new passphrase beside a vault it cannot open.
- The SDK keeps its vault and wake directories out of device backups. An old copy of a vault must never be opened, because its encryption state would run backwards.
- The protobuf wire schemas live in `crates/pigeon-core/proto/`, inside the crate, so `pigeon-mesh`, `pigeon-core`, and `pigeon-client` each build as a crates.io package. CI packages all three; none is published yet. The wire format and the app's generated Swift types are unchanged. `pigeon-core` 0.4.1.

### Fixed

- An app that embeds Pigeon and holds its own keys is not woken every 2 seconds while the phone is locked, to send group delivery receipts it cannot sign yet. They go out once the keys are readable. `pigeon-client` 0.13.0.
- A group message that an app built on Pigeon, or the terminal client, received now counts as delivered for its sender. They queued the receipt and never sent it, so the sender's count stalled. They now send receipts in batches on the app's schedule: at least 2 seconds after they record a message, and later in a large group. `pigeon-client` 0.12.0, `pigeon-cli` 0.4.7, `PigeonClientSDK` 0.12.0, `pigeonwire` 0.12.0.
- Reading a group message from someone who has since left the group no longer stops the read receipts for everyone else's messages. `pigeon-client` 0.12.0.
- Someone typing in a group shows up also when a message or a receipt arrives at the same moment. An app built on Pigeon dropped the typing signal then. `pigeon-client` 0.12.0.
- An invite link that expired is gone from `invites`, and a request to join with an expired link shows as expired, also when the app was closed at that moment. `pigeon-client` 0.12.0.
- A user of `pigeon-client` with more than four relays has a working contact card again. The card names the first four, as in the app. Before, setting a fifth relay failed after it was saved, and the vault could not be opened again. `pigeon-client` 0.11.0.
- An app that embeds `PigeonClientSDK` also drains relays the user dropped while iOS suspends it. Contacts who had not seen the new card yet still send there. `PigeonClientSDK` 0.11.0.
- An admin who joined a group, rather than creating it, can add members. Their Welcome left out the ratchet tree, so the person showed up in the roster but could never open the group. Groups you already joined are corrected too. `pigeon-core` 0.5.2.
- Someone who was removed from a group, or left it, can be added again or rejoin by link. A Welcome from before the removal still reopens nothing. Someone who became an admin after the removal can't add them back. `pigeon-core` 0.5.2.
- An invitation nobody answers no longer blocks every later invitation to that group. Invite the same person again to resend it. To cancel it, remove them from the group or remove the contact. `pigeon-core` 0.5.2.
- An admin with a change still waiting to be ordered no longer gets stuck when the group moves to another relay, or when a recovery they started loses to the old relay. Starting a recovery replaces your own unordered change. `pigeon-core` 0.5.2.
- Typing indicators no longer make unread group messages unreadable. A group now tolerates 64 messages out of order, like a 1:1 chat, instead of 5, and the app and `pigeon-client` ignore live signals until they have read the backlog. Your device keeps the keys of more skipped messages for this. App 2.4.6, `pigeon-core` 0.5.2, `pigeon-client` 0.8.2, `PigeonClientSDK` 0.8.2, `pigeonwire` 0.8.2.
- Adding a contact's card again sends a new copy of the request that opens the chat, in case a relay lost the first. `pigeon-core` 0.5.2.
- Leaving one group no longer stops delivery receipts in your other groups. `pigeon-core` 0.5.2.
- What someone else sends can no longer stop the app from messaging. If you joined a group and a member then reacted to a message from before you joined, the app could not place the reaction and kept trying. Until it succeeded, every chat stopped sending and receiving, and the app could not unlock after a restart. It now ignores a reaction or receipt for a message it does not have, shows group text it cannot read with replacement characters, and drops anything else it cannot use. Only a failure on your own device, such as a failed save, is retried. A phone that is already stuck recovers when it updates. App 2.4.1.
- Group messages and edits must be valid UTF-8, as 1:1 messages already had to be. The core refuses anything else and carries on with the next message. `pigeon-core` 0.4.2.
- A message sent twice under the same id no longer stays in the queue for good. In `pigeon-client` it held back every later event, and the app sent its receipt again on every command. App 2.4.1, `pigeon-client` 0.5.4, `PigeonClientSDK` 0.5.4, `pigeonwire` 0.5.4, `pigeon-cli` 0.4.2.
- A client that has read a large group page no longer costs the relay up to 10 MB of memory for as long as it stays connected. 32 such clients held 373 MB; now they hold 44 MB. The relay sends large messages in 64 KiB WebSocket fragments and limits what the kernel buffers for each connection. Relay 0.9.2.
- The relay starts with whatever it holds, even if its limits are set lower than that. Before, a lowered group or commit limit stopped it from starting. Relay 0.9.2.
- The relay never deletes mail it accepted to make room. A full mailbox, or a full relay, used to drop its oldest mail, and a restart deleted whatever was past the limits. Now the new message is refused, and the sender's app keeps it and tries again. Relay 0.9.2.
- One client can no longer use up the relay's storage for everyone. Past half of any limit, each source address has a small allowance, and mailboxes, groups, and commit logs have byte limits of their own. IPv6 clients count by /64 network, not by single address. Relay 0.9.2.
- A group's public keys stay on disk, so 10,000 registered groups take megabytes of relay memory instead of gigabytes. Relay 0.9.2.
- Mail sent to a mailbox address written in uppercase reaches its owner, including mail stored before the update, and envelope ids no longer show how much mail a relay handles. Relay 0.9.2.
- The relay stays up when a client asks for data and does not read it. Replies were bounded by count, not bytes, so four idle readers of one large group entry took the relay from 42 MB to 2.9 GB; the same load now peaks at 94 MB. Relay 0.9.1.
- Mail that arrives while a long backlog is being delivered reaches the same connection, in order. Before, the relay skipped it once 256 envelopes were waiting, and it arrived only after a reconnect. Relay 0.9.1.
- A new connection always gets a mailbox's live mail. When two older connections were still open, often dead ones, the relay said `authenticated` and delivered nothing new. The newest now replaces the oldest, and the relay closes mailbox readers that send nothing for 90 seconds. Relay 0.9.1.
- A message that arrives within 30 seconds of the last push wakes a locked phone when the 30 seconds end, if it is still waiting on the relay. Before, that push was dropped. A mailbox still gets at most one push every 30 seconds. Relay 0.9.1.
- Turning Connectivity off closes every relay connection. Group and 1:1 connections used to stay open or reopen after the next message, and attachments kept transferring. App 2.4.2.
- A message that the notification extension collects during a move to a new phone is no longer erased with the old phone. The old phone reads collected messages before it exports, and the relay keeps anything later for the new phone.
- A message that the notification extension takes off the relay while Pigeon is open shows at once. It used to wait until you left the app and came back.
- The app fetches an attachment only from your own relays or the group's relays. It used to connect to any server the sender named, which let a contact learn your IP address. An attachment that names another server shows as no longer available.
- **Resend** sends the message again. It used to do nothing once the message had left the queue. The message keeps its id, so a contact who already has it sees one copy.
- Messages the notification extension collects are applied in the order they arrived, even when several arrive in the same millisecond or the clock steps back.
- Unlocking after a crash applies each waiting event once. It used to repeat entries in a message's edit history and send a second delivery receipt.
- An unlock that fails part way stays on the unlock screen and says so.
- Opening the app no longer asks relays to forget a push token that is still valid.
- If you set a passcode after installing Pigeon, the next unlock puts the storage key behind Face ID or the passcode.
- Someone typing no longer raises a "New message" notification while Pigeon is locked.
- Join requests name a contact you already have, with their verified badge, and show the safety number for every requester. Every request used to say "Unknown requester" and show raw hex. App 2.4.3.
- Pigeon hides its whole screen, open sheets included, in the app switcher and while the screen is recorded or mirrored. Sheets used to show through, and the app switcher showed your chats.
- Group Info and Add Member have their titles and buttons again.
- The contact scanner keeps scanning after a code it can't use, and says when Pigeon isn't allowed to use the camera.
- Join Group asks for the invite link only. An invite is too long for a QR code, so there was never one to scan.
- An edit or a delete for everyone that Pigeon refuses in a 1:1 chat now says why, and keeps the text you typed.
- A 1:1 message shows "Sent" once a relay has it. It used to show "Sent" as soon as it was queued, even with no connection.
- Link previews are never fetched from a local or numeric address written with a trailing dot, or in hex or octal.
- A phone with more than eight relays, or a relay added with a user name in its URL, can move to a new phone. The move used to fail.
- A staged move whose data is damaged can be discarded.
- Cleaning up old media no longer breaks an attachment that is still downloading.
- A client no longer saves a checkpoint it cannot load. The core checked its limits (64 MiB, and 1,024 contacts or groups) only at launch, so one contact too many was accepted and the next launch failed. It now refuses the command that would pass a limit. A client that is already past one opens, and acknowledging, removing a contact, and leaving, removing from, or dissolving a group still work, so it can make room. App 2.4.4, `pigeon-core` 0.5.0.
- A message that arrives while your device's queue is full is no longer lost. The core reported the full queue as a fault in the message, so the relay's copy was deleted. It now returns `Error::ClientFull`, the relay keeps its copy, and an effect can always be acknowledged, even under a command id used before. App 2.4.4, `pigeon-client` 0.6.0, `PigeonClientSDK` 0.6.0, `pigeonwire` 0.6.0.
- Messages from someone who added you first are no longer lost. If Alice added Bob and wrote before Bob added her, Bob's core dropped everything she sent, and Alice saw it as sent. The core now holds it, unseen and with no delivery receipt, and raises it in order once Bob adds Alice or accepts her request. Group invitations wait the same way, because only a contact may ask to add you to a group. It holds at most 64 items or 512 KiB from one person, and 4 MiB in all; past that the relay keeps the rest. Declining or blocking her deletes what was held. App 2.4.5, `pigeon-core` 0.5.1, `pigeon-client` 0.8.1, `PigeonClientSDK` 0.8.1, `pigeonwire` 0.8.1.
- Strangers and contacts can no longer fill the queue your other chats share. A new KeyPackage from someone replaces the last Welcome waiting for them. Message requests have their own 4 MiB budget. When 50 requests are waiting, the oldest one that never sent its first message makes room. A contact whose relays never answer can hold at most a quarter of that queue, 256 items or 4 MiB. Past 128, receipts to them are dropped, and past 256 a new message to them is refused so you can send it later. Answers to their group invitations stop at 32. `pigeon-core` 0.5.0.
- One group member can no longer stop your other groups by sending messages for a future epoch. Each group holds at most 64 of them, or 2 MiB, and the group's log moves on past the rest. `pigeon-core` 0.5.0.
- One joiner can no longer block an invite link's inbox. Join material the group can never use is refused for good, and only material that arrives while another change is pending is kept. `pigeon-core` 0.5.0.
- A contact who reuses a message id no longer brings back an event you already handled, which sent the host into a loop. The core remembers at least the last 512 message ids for this, and answers a real resend with a new delivery receipt. Once an id ages out, its event comes back with the same event id. `pigeon-core` 0.5.0.
- 1:1 envelopes that do not decode are deleted from the relay instead of tried again on every reconnect. `pigeon-core` 0.5.0.
- The core no longer keeps a KeyPackage for every group join request it answers. It keeps the newest 4 for each group and 128 in all. `pigeon-core` 0.5.0.
- Delivery, contacts, and vaults in `pigeon-client` 0.7.0, `PigeonClientSDK` 0.7.0, `pigeonwire` 0.7.0, and `pigeon-cli` 0.4.4:
  - A message the client could not store, for example because the disk was full, is asked for again after a short delay. Before, it waited for the next reconnect, and a relay you had left could be dropped with the message still on it.
  - Messages a suspended iOS app spooled are applied in the order they arrived, also when several arrived in the same millisecond or the clock stepped back.
  - An unreachable relay no longer builds up copies of each unsent message.
  - Accepting someone again after blocking or declining them works. So does adding someone whose own request reached you first, from an account directory, a link, or a scanned card. Before, the contact looked accepted but every message to them failed.
  - A crash while adding, accepting, declining, blocking, or unblocking someone is finished when the client opens again.
  - Attachments are fetched only from your own relays and your groups' relays, current ones and ones left in the last 60 days. A contact could name any server in an attachment and learn your IP address when you opened it. Anything else fails with the new `AttachmentError::UnknownRelay`.
  - Attachments work in a group whose relay is an `https://` URL.
  - If the program stops while it creates an identity, creating again works. A finished identity is still never replaced.
  - The host no longer gets a `Delivered` event for a message it never sent, such as the card update after a relay change (0.8.0).
  - The terminal client saves history before it acknowledges a message, also when an earlier save failed.
- Sending again under the same id sends nothing twice, also when the second call writes the id in the other letter case. Swift writes UUIDs in uppercase, and Python and most databases in lowercase. `pigeon-client` 0.8.3, `PigeonClientSDK` 0.8.3, `pigeonwire` 0.8.3.
- The `PigeonClientSDK` XCFramework zip is 39 MB, down from 119 MB (#256). The `sdk` Cargo profile asked for fat LTO, which Cargo never ran for `pigeon-ffi`, but it still compiled every dependency with embedded LLVM bitcode, 105 MB of each 161 MB static lib. The profile drops LTO, and UniFFI's bindings generator moves behind a `bindgen` feature, so the static libs no longer carry it. What the SDK adds to an app is unchanged at 6.7 MB. Generate bindings with `cargo run --features bindgen --bin uniffi-bindgen`.

## [2.4.0] - 2026-12-07 (beta)

1:1 messages are sealed: once both people run 2.4.0, a relay sees who a
message is for but not who sent it or which chat it belongs to. Adding a
contact still shows the relay both people, and the relay still sees IP
addresses. This release also fixes a relay crash on the first push and an
attachment bug where one group member could make the app show their bytes as
another member's. Use relay 0.8.1.

### For relay operators

- Deploy relay image `v0.8.1` with app 2.4.0, the terminal client 0.4.1, and `pigeon-client` 0.5.2. It fixes the crash on the first APNs push; operators running push must update. It needs no configuration changes, and app 2.3.x keeps working with it.

### Added

- Sealed sender for 1:1 chats ([ADR 0016](docs/adr/0016-one-to-one-messages-are-sealed-to-the-recipient.md)). Once your contact's app says it can open sealed messages, each message to them is sealed under a key only your chat holds, so a relay sees who a message is for but not who sent it or which chat it belongs to. Before, the chat id in every message let a relay link the two people in a chat. Adding a contact still shows the relay both of you, and the relay still sees your IP address. Chats with someone on 2.3 stay unsealed until they update. `formal/sealed_sender.pv` and `formal/sealed_sender_unlinkable.pv` model it. App 2.4.0, `pigeon-core` 0.4.0.
- ProVerif models of invite links, the identity move, attachments, edits and receipts, and group registration, coordinator receipts, and recovery, so every protocol step Pigeon adds on top of MLS has one. `scripts/verify-protocols.sh` runs them all. The models record one known gap: a plain member can block a group recovery by registering the replacement coordination id first. That costs the group its recovery, not its privacy.

### Fixed

- A relay can no longer tie a 1:1 message to its sender through the envelope or the publish. The app and `pigeon-client` write zeros where the session envelope named the sender's mailbox; older apps still read it. A deposit's request id is a hash of the recipient and the ciphertext, not the core's item id, which could be a digest the relay had seen. The app sends typing only on its own connections that never sign in to your mailbox; when none is open it drops that signal and keeps a connection open for two minutes, so the next one goes out. App 2.4.0, `pigeon-mesh` 0.3.2, `pigeon-client` 0.5.2, `PigeonClientSDK` 0.5.2, `pigeon-cli` 0.4.1.
- The app no longer shows one group member's attachment bytes as another's. It named received media by the first chunk's locator only, so a member who shared that chunk could fill the cache first. Stored media is now named by a hash of the whole attachment pointer. App 2.3.5.
- The relay and the clients use `serde_json` 1.0.157, which fixes RUSTSEC-2026-0649 and RUSTSEC-2026-0650: a crafted JSON input could overflow the parser's stack or slip invalid content through `RawValue`.
- The relay no longer crashes the first time it sends an APNs push. `jsonwebtoken` 10 needs a crypto backend chosen at build time; none was, so signing the APNs token panicked and took the relay down. It now uses `aws_lc_rs`, which the workspace already ships. Relay 0.8.1; operators running push should update.

## [2.3.4] - 2026-12-06 (beta)

Pigeon gets the everyday tools of a messaging app: photos, videos, and files
with a Photos viewer, link previews built on the sender's phone, read receipts,
typing indicators, edits within 15 minutes, delete for everyone within 24
hours, reactions in groups, mute, blocking that reaches into groups, pinning,
archiving, and search. Everything stays end-to-end encrypted, and the relay
still holds no message keys. Use relay 0.8.0.

### For relay operators

- Deploy relay image `v0.8.0` with app 2.3.3, the terminal client 0.4.0, and `pigeon-client` 0.5.1. Budget disk for the blob storage that 0.7.0 added, described below. Relay 0.8.0 needs no other configuration.
- Deploy relay image `v0.6.0` with app 2.0.0, the terminal client 0.2.0, and `pigeon-client` 0.1.1. It is the 2.0.0 relay; the 0.5.5 version that release named was never published because the release gate's end-to-end suite failed, so the newest published tag was `v0.5.4`, which 2.0.0 clients cannot use. The steps under 2.0.0's **For relay operators** apply.
- Relay 0.7.0 adds blob protocol 1 on `/blob/ws` for encrypted attachments, stored in `blobs.sqlite3` in the state directory. Budget disk for `PIGEON_RELAY_BLOB_TOTAL_BYTES` (default 10 GiB); `PIGEON_RELAY_BLOB_SCOPE_BYTES` (default 1 GiB) and `PIGEON_RELAY_BLOB_TTL_SECS` (default 30 days) are in [Host a relay](docs/host-a-relay.md). Clients need it to send photos, videos, and files (#261).
- Relay `v0.8.0` speaks mailbox protocol 6 and group relay protocol 10 as well as 5 and 9, so clients on either keep working; no configuration changes. Clients that use the new versions send read receipts, edits, and deletes without a push wake-up and typing indicators that the relay never stores (#278).

### Added

- The terminal client shows edits, deletes for everyone, and read receipts from the other person, and typing from the app, and sends its own edits, deletes, and read receipts. `/edit <text>` replaces your last message for 15 minutes and `/unsend` deletes it for everyone for 24 hours; `/history` shows earlier versions above an edited message. Read receipts are on per conversation until `/receipts off`, which stops both sending and showing them. A change that does not come from the original sender, or arrives after its window by this device's clock, is ignored. `pigeon-cli` 0.4.0 (#278).
- Edit a message you sent for 15 minutes, or delete it for everyone for 24 hours, by touching and holding it, in 1:1 chats and groups (#278, [ADR 0014](docs/adr/0014-message-changes-and-presence-ride-in-mls.md)). Delete for everyone asks first. Others see "Edited" under the message and can tap it to see up to 20 earlier versions, or "This message was deleted" in place of a deleted one, whose text, earlier versions, and reactions are dropped. Each phone checks that the change comes from the message's sender and is inside the window by its own clock, and ignores it otherwise. Read receipts show "Read" in 1:1 chats and "Read by N" in groups; they are on by default, and turning them off in a chat's info stops both sending and showing them there. A chat on screen shows when the other person is typing. Typing is never sent to a blocked contact, a group with a blocked member, or a message request, and none of these makes a notification. The app speaks mailbox protocol 6 and group relay protocol 10, so receipts, edits, and deletes arrive without a push and typing is never stored by the relay; with an older relay typing is not sent. App 2.3.0.
- `pigeon-client` sends and reports edits, deletes for everyone, read receipts, and typing in 1:1 chats and groups ([ADR 0014](docs/adr/0014-message-changes-and-presence-ride-in-mls.md)). `edit_text`, `delete_for_everyone`, `mark_read`, and `set_typing`, and their group forms, queue them; hosts get `MessageEdited`, `MessageDeleted`, `Read`, `Typing`, `GroupMessageEdited`, `GroupMessageDeleted`, `GroupRead`, and `GroupTyping`, each naming the sender MLS authenticated. `change::check` decides whether an edit or delete may apply, against the original the host recorded. The Swift SDK carries the same events and methods. `pigeon-client` 0.5.0, `PigeonClientSDK` 0.5.0 (#278).
- Blocking someone fully protects you in groups ([ADR 0015](docs/adr/0015-blocking-reaches-into-groups.md)). `pigeon-core` refuses a group Welcome whose adder you blocked: it joins nothing, raises no event, and ends the join by invite link that the Welcome answers as declined, so every client agrees. In the app, a blocked member's messages in a group you share show as "Message from a blocked person" until you tap to reveal one; they raise no alert, count as no unread message, and are left out of the chat list preview, reply quotes, search, and reaction counts. Unblocking shows them again. `pigeon-client` adds `Client::is_blocked` so a host can collapse them too. App 2.2.5, `pigeon-core` 0.3.5, `pigeon-client` 0.4.1 (#293).
- `pigeon-core` sends and receives edits, deletes for everyone, read receipts, and typing indicators in 1:1 chats and groups (#278, [ADR 0014](docs/adr/0014-message-changes-and-presence-ride-in-mls.md)). `SendGroupEdit`, `SendGroupDeletion`, `SendGroupReadReceipts`, and `SendGroupTyping` each queue one group message; members get `GroupMessageEdited`, `GroupMessageDeleted`, `GroupTypingChanged`, and `GroupMessagesRead`, the last only for their own messages. Edits, deletions, and read receipts are `QUIET` items and typing is `LIVE`; typing is refused for a chat that is not open yet. `check_message_change` decides who may edit (15 minutes) or delete (24 hours) a message, and `pigeon-ffi` and the `PigeonFFI` Swift facade expose it with the new commands, events, and 1:1 bodies. `pigeon-core` 0.3.4.
- React to group messages. Touch and hold a group message for the same three quick reactions as a 1:1 chat; choosing your current reaction again removes it. `pigeon-core` gains the `SendGroupReaction` command (`ClientCommand::send_group_reaction`), which encrypts a `GroupReaction` for the group and reports it to the sender as the same `GroupReactionReceived` event other members get. An empty reaction removes the sender's earlier one, and a reaction is at most 128 bytes in 1:1 and group chats alike. `pigeon-client` adds `Client::send_group_reaction` (#294). App 2.2.6, `pigeon-core` 0.3.6, `pigeon-client` 0.4.2.
- Share a web link or text into Pigeon from another app's share sheet. The share extension only saves it on the phone; the next time you open Pigeon it asks which chat to put it in and fills that chat's message box, and nothing is sent until you tap send. App 2.2.1.
- Mute a 1:1 or group chat for 1 hour, 8 hours, 1 week, or always, from the chat's menu or the group's info screen. A muted chat makes no sound and shows no banner while Pigeon runs, and keeps counting unread messages. While Pigeon is not running, the phone still shows the relay's generic alert, because the notification extension cannot tell which chat a message is for ([ADR 0012](docs/adr/0012-muting-a-chat-is-local-and-the-locked-alert-stays-generic.md)). App 2.1.0.
- Search chats and messages from the field at the top of the chat list. Matching chat names come first, then matching messages, newest first, ignoring case and accents. Search reads only the history already open in Pigeon's memory: nothing is indexed by Spotlight, saved, or sent anywhere, and deleted or cleared messages are not found. App 2.2.3.
- Organize the chat list. Swipe right on a chat to mark it read or unread or to pin it; swipe left to archive it or delete it; touch and hold for the same actions plus mute. Pinned chats list first in their section. Archived chats move to an Archived row at the bottom and come back when a new message arrives, unless the chat is muted. Deleting a 1:1 chat or clearing a group's history asks first and removes the messages from this iPhone only; you stay in the group. App 2.2.2.
- Touch and hold a message to copy it or delete it from this iPhone (Delete for Me, after a confirmation); others keep their copy, and a message still sending cannot be deleted. Copied text is marked local only, so Universal Clipboard does not send it to your other devices. In groups, touch and hold a message to reply: the reply quotes it, and group reactions now show under the message. App 2.1.2.
- Block someone from a 1:1 chat's menu, from their contact info (tap the name at the top of the chat), or from a group member's menu, even when they are not a contact. Each asks first. A blocked group member shows as Blocked in the group's member list, where you can unblock them; their group messages still arrive, as in `pigeon-client`. Blocking a sender from a message request also asks first. App 2.1.1.
- The chat list shows each chat's unread count and a bell for a muted chat. Group messages raise a banner or notification like 1:1 messages. App 2.1.0.
- The wire format for edits, deletes for everyone, read receipts, and typing indicators in 1:1 chats and groups (#278, [ADR 0014](docs/adr/0014-message-changes-and-presence-ride-in-mls.md)). `DirectApplication` and `GroupApplicationContent` gain an edit, a deletion, a read receipt, and a typing body; `OutboundItem.delivery` marks items a relay should store without a push (`QUIET`) or never store (`LIVE`). `pigeon-core` 0.3.2.
- Relay mailbox protocol 6 and group relay protocol 10 (#278, [ADR 0014](docs/adr/0014-message-changes-and-presence-ride-in-mls.md)). A protocol 6 `publish` takes `delivery`: `quiet` stores the entry without a push, and `live` stores nothing and hands the ciphertext to the recipient's open protocol 6 subscriptions as a `signal` frame. Group relay protocol 10 adds `quiet: true` to `append` and a `signal` frame that reaches the group's other open protocol 10 sessions and is never stored. The sender gets the same reply whether or not anyone is connected, and each connection may send 20 live frames per 10 seconds. Relay 0.8.0; `pigeon-core` 0.3.3 for the new golden frames under `proto/relay/`.
- `pigeon-client` offers mailbox protocols 5 to 6 and group relay protocols 9 to 10 and carries each outbound item by its `delivery`: a `QUIET` item quietly where the relay speaks the new version and as an ordinary entry where it does not, and a `LIVE` item once, on a connection open when it is sent, or not at all. `route::relay_delivery` makes that choice as a pure function. Inbound `signal` frames are applied like any message and never acknowledged. `Deposit` gains a `delivery` field. `pigeon-client` 0.3.0, `PigeonClientSDK` 0.3.0.
- `pigeon-core` seals attachments and carries their pointers in messages (#261). `AttachmentSealer` and `AttachmentOpener` seal and open 1 MiB AES-256-GCM chunks, `blob_locator` names a blob, and `PigeonClient::sign_group_blob_put` signs a group relay blob put with the member's capability key. `DirectMessage`, `GroupText`, `SendGroupMessage`, and `GroupMessageReceived` carry up to 10 validated `AttachmentPointer`s, and a message's text may be empty only when it has one. `pigeon-core` 0.2.7.
- Links, email addresses, and phone numbers in chats are tappable, and a long press offers open, copy, and share for each. A link shows a preview card with its title, site, description, and real host. Your phone builds the preview when you send, with no cookies, at most 512 KiB of HTML, 3 redirects, and 8 seconds, and never for an IP address, a local name such as `printer.local`, or Pigeon's own links. Remove a preview from the composer before sending, or turn previews off under Menu, Privacy. People you message never load the link. Pigeon contact and group invite links show a native card and open in the app, and a host with Unicode or punycode labels is shown in its `xn--` form and asks before opening. App 2.2.0.
- Texts can carry a link preview (URL, title, site name, description, and the index of an image attachment in the same message) that the sender's app builds and sends inside the encrypted message. Receivers never fetch the link. The core refuses a preview whose URL is not an http or https link shown in the text, whose image index names no image attachment of the message, or whose fields are over their bounds. `pigeon-client` reports received previews on `Message` and `GroupMessage` events ([ADR 0013](docs/adr/0013-the-sender-builds-link-previews.md)). `pigeon-core` 0.3.0, `pigeon-client` 0.2.0, `PigeonClientSDK` 0.2.0.
- `pigeon-client` sends and fetches attachments (#261). `Attachments` seals a file a chunk at a time and uploads it over blob protocol 1 to the contact's first card relay that stores every chunk, or to the group relay. `send_message` and `send_group_message` send text with attachments, the `Message` and `GroupMessage` events list the ones received, and `Attachments::fetch` verifies and opens them, with `AttachmentError::Missing` when the relay no longer has one. The blob frames are in `proto/relay/blob-v1/`. `pigeon-client` 0.4.0: the new event fields break exhaustive patterns. `PigeonClientSDK` 0.4.0.
- The terminal client sends and saves files (#261). `/file <path>` sends a file of up to 100 MiB as it is, without removing its metadata. Received files are listed under their message with a number, and `/save <n> [dir]` downloads, checks, and writes one under a safe name that never replaces an existing file. History keeps each file's pointer sealed in the vault. `pigeon-cli` 0.3.0.
- The iOS app sends and receives photos, videos, and files in 1:1 chats and groups, end-to-end encrypted (#261). Attach up to 10 from the photo library, the camera, Files, a paste, or a drop. Photos are re-encoded as JPEG without location or camera metadata unless you choose "Location included" for that message; videos are exported to HEVC 1080p without metadata, up to 100 MB. Media uploads to the contact's card relay or the group relay before the message is sent, with progress and Retry. Received photos show their thumbnail at once and load when you view them; videos and files load on tap and open in Quick Look. Received media is sealed under the vault key, one file per attachment, and a failed save shows Retry. Every received image is decoded with a pixel cap, and deleting a chat, a message, or a group's history, or a sender deleting a message for everyone, deletes its media. The FFI exposes chunk sealing and opening, pointers, and group blob-put signing, which the SDK's generated bindings also list. The relay corpus README lists the app's blob corpus test. App 2.3.1, `pigeon-core` 0.3.7, `PigeonClientSDK` 0.5.1.
- Each chat has a Photos viewer (#261): a grid of every photo and video sent in it, newest first, opening into a full-screen pager with zoom, the sender and time, Show in Chat, Save to Photos, and Share. Saving asks for add-only access to the photo library the first time. Tapping a photo or video in a chat opens the same pager. A group's Photos viewer leaves out members you blocked. App 2.3.2.

### Changed

- While Pigeon is open and unlocked, it no longer shows the relay's generic "New message" alert on top of its own banner, so each message alerts once. App 2.1.0.
- Receiving while locked is always on. The "Receive while locked" toggle in Advanced settings is gone, the root identity seed is always `AfterFirstUnlockThisDeviceOnly`, and the notification service extension always spools. An install that had turned it off is rewritten on its next unlocked launch; a failed rewrite shows a diagnostic and retries at the next unlock ([ADR 0010](docs/adr/0010-receiving-while-locked-is-always-on.md)).

### Fixed

- Editing a message keeps its link preview while the link is still in the text; the composer no longer fetches a new preview during an edit, since an edit carries none. App 2.3.4.
- The link section of a message's menu says Copy Link, Copy Address, or Copy Number instead of a second plain Copy.
- The iOS CI job builds again: the Xcode scheme's XCFramework step now keeps `PIGEON_SKIP_FFI_BUILD`, so CI reuses the XCFramework it built instead of rebuilding without `protoc`.
- Blocking a group member stops your read receipts from covering their messages, so they no longer learn when you opened the group. The app and `pigeon-client`'s `mark_group_read` both leave a blocked member's messages out of group read receipts. App 2.3.3, `pigeon-client` 0.5.1.
- Copy on a link, email address, or phone number in a message is local only, like copying a whole message, so Universal Clipboard does not send it to your other devices. App 2.3.3.
- The in-app banner for a group message with only attachments names them, such as "Ana: Photo", instead of ending after the sender's name. App 2.3.3.
- The docs describe app 2.3.2, relay 0.8.0, `pigeon-cli` 0.4.0, and `pigeon-client` 0.5.0. How It Works covers edits, deletes, read receipts, typing, link previews, and blocking, with a new diagram. Delivery and Privacy and the security model say what a relay learns from quiet and live delivery and from attachment blobs. The terminal client, embedding, and relay hosting guides list the new commands, events, protocol versions, and blob settings. The privacy policy says that sending a link loads the page on your phone, how relays store photos and files, and how Pigeon uses the camera and photo library. Website 0.2.3.
- The website and the privacy policy say that the official relay and push wake-ups are on by default, that each of your relays receives your push token and only the official relay keeps it, in memory, and that local delivery also uses Wi-Fi. The home and support pages say the iOS app is source available rather than open source, and the support page's contributor guide link works again. Website 0.2.2.
- `pigeon-client` hosts and the app use less CPU idle and while groups form. A snapshot is kept until the core commits a new checkpoint generation, so reconcile ticks no longer hash every group policy or re-verify invite signatures. A commit no longer exports unchanged OpenMLS entries again, and `pigeon-client` no longer unseals the previous checkpoint to check its generation. In release builds, fifteen idle peers in a group use 40 ms of CPU a minute instead of 180 ms, and a fourteen-member group forms with 1.13 s of CPU instead of 1.72 s (median of 5 runs each, `scripts/measure-client-cpu.sh`). `pigeon-core` 0.3.1.
- An idle `pigeon-client` host or app uses less CPU. Each snapshot used to verify every group member's ML-DSA-65 key binding again; the core now verifies a stored group policy once per process and reuses it until the policy's bytes change. A snapshot of a 14-member group takes 0.29 ms instead of 0.95 ms in release builds. `pigeon-core` 0.2.6.
- The iOS build has no compiler, protoc, or tool warnings. The notification service extension hands iOS its alert exactly once under a lock instead of capturing itself across a task, and `group.proto` no longer imports `identity.proto` it does not use. The Xcode scheme builds the XCFramework from a clean environment, so `cargo`, `xcrun`, and `xcodebuild` no longer warn about Xcode's build settings. App 2.0.1, `pigeon-core` 0.2.5.

### Beta status

- Checked in the iOS Simulator against the production relay and the terminal client, and by 512 app tests and the end-to-end suite. Not yet checked on physical iPhones: QR scanning, locked-device delivery, the share sheet, the camera, BLE, and the notification extension's memory.
- Pigeon has not received an independent security audit. This beta is not a production-secure release.

**Relay:** 0.8.0 · **Terminal client:** `pigeon-cli` 0.4.0 · **Embedding SDK:** `pigeon-client` 0.5.1 and `PigeonClientSDK` 0.5.1, not yet published.

## [2.0.0] - 2026-12-05 (beta)

This is the post-quantum release. Every asymmetric primitive Pigeon controls is
now ML-KEM-768 or ML-DSA-65, with no classical component
([ADR 0002](docs/adr/0002-post-quantum-only-asymmetric-cryptography.md)). It is
a clean break: nothing in it talks to an earlier app, terminal client, or relay.

### Breaking

- Every chat, 1:1 or group, is an MLS group on the post-quantum ciphersuite `0x0051` (ML-KEM-768, ML-DSA-65, AES-256-GCM). A 1:1 chat is a group of two, opened with a KeyPackage and a Welcome, so the person whose card you scanned must come online once before your first message goes out. Olm and `vodozemac` are gone ([ADR 0004](docs/adr/0004-one-to-one-chats-are-two-member-mls-groups.md)).
- Identity, MLS, group capability, recovery, and coordinator keys are ML-DSA-65. Safety numbers are derived from the two SHA-384 member ids, so every contact must compare safety numbers again.
- Contact cards are version 4: a member id, a mailbox address, a name, and relay URLs, about 132 bytes. Older cards are refused with a request to share the card again.
- Relay mailbox addresses are the SHA-256 of `pigeon/mailbox-address/v1` and the ML-DSA-65 public key. Relay mailbox protocol 5 and group relay protocol 9 are the only versions a relay accepts.
- Moving an identity to a new phone uses ML-KEM-768. Both phones need this release.
- The terminal client's vault is format 2. A format 1 vault is refused; create a new identity with `pigeon init`.

### Added

- `Pigeon/PigeonClientSDK` is a Swift package (MPL-2.0) that embeds Pigeon messaging in another app: 1:1 chats, groups, invite links, requests and blocking, relay changes, and directory-vouched contacts, over `pigeon-client` through UniFFI. The host gives it a storage directory, a passphrase (or a random one kept in the Keychain), relay URLs, and optionally a private relay CA and a key directory, and records each event before acknowledging it. Build it with `pigeon-ffi/build-xcframework.sh --sdk`; the app's XCFramework is unchanged. Keeping the client's relay connections alive while iOS suspends the app is not solved.
- An embedding guide, [Embed Pigeon in your app](docs/pigeon-client/index.md), with Rust and Swift quickstarts, the event contract, and trust levels. Its code comes from `pigeon-client/examples/quickstart.rs` and the SDK's `QuickstartTests.swift`, which run against a live relay. `pigeon-client` and `PigeonClientSDK` (`Pigeon/PigeonClientSDK/VERSION`, 0.1.0) follow a 0.x policy: a minor bump for each breaking API change. `scripts/package-sdk.sh` and the manual `SDK package` workflow build the SDK's XCFramework zip, its SwiftPM checksum, and a package that downloads it; nothing is published yet.
- An app that embeds `pigeon-client` and has its own accounts can add a contact from its key directory with `add_vouched_contact`. Such contacts message each other without a request and are marked vouched by that directory, not verified in person, until the safety number is compared. A directory that later gives an account a different key adds a separate contact and a `DirectoryKeyChanged` event; the old contact and chat stay as they were ([ADR 0008](docs/adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)).
- On first launch after the update, an iPhone with a classical identity shows a full-screen notice before anything else runs. It lists what is erased (contacts, chats, history, groups, display name) and what is kept (relay list, app settings). The reset runs only after **Create New Identity**, a second confirmation, and device-owner authentication. **Not Now** pauses with nothing deleted.
- A group's Welcome is stored once on the group relay as a Welcome drop, and each new member gets a small notice to fetch it ([ADR 0005](docs/adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)). Groups of 13 or more can form over relays, and people who join through an invite link join.
- `deny.toml` bans classical asymmetric crates as direct dependencies, and `scripts/check-swift-classical-crypto.sh` refuses CryptoKit `Curve25519` and `P256`. Both run in `scripts/check.sh` and CI.
- `scripts/e2e.sh` runs an end-to-end suite with no simulator: `pigeon-client` peers pair by card, message both ways, accept a request, get delivery receipts, recover a message after a crash, and survive a relay restart, all against a real relay behind a real `X25519MLKEM768` TLS proxy. Publishing the relay image waits for it. The relay image (0.5.5) includes the harness crate's manifest in its build workspace; the relay is unchanged.
- `pigeon-client` carries group traffic over the group relay (protocol 9): it registers a group with the relay's proof-of-work admission, authenticates each member's capability with a challenge the core signs, appends messages, and fetches them, moving the relay's cursor only after the core has applied every fetched entry. A host receives each group text once as a `GroupMessage` event.
- `pigeon-client` deposits a group's Welcome drop on the group relay and fetches the drops it is invited to, each on its own short-lived socket, so a group whose Welcome is larger than a mailbox entry forms between `pigeon-client` hosts. A drop whose bytes do not match the notice's hash, or that the relay no longer has, ends the fetch and is reported.
- `pigeon-client` has a groups API: `create_group` with contacts (large groups form in batches), `send_group_text`, `add_group_member`, `remove_group_member`, `promote_group_admin`, `demote_group_admin`, `rename_group`, `leave_group`, `dissolve_group`, and `groups`. A host receives `GroupCreated`, `GroupChanged` (each membership or settings change, once the relay coordinator ordered it), `GroupInviteeNotAdded`, `GroupSecurityWarning`, and `GroupActivity` events, and a `Sent` event for each group text the relay stored, as for 1:1 texts. A host's own group texts are no longer reported back to it as `GroupMessage` events. Refusals are typed `GroupError`s that say what to fix.
- The terminal client trusts a relay behind a private CA when given its root with `--relay-ca <pem file>` or `PIGEON_RELAY_CA_FILE`. The CA is added to the public WebPKI roots, never in their place, and the key exchange stays `X25519MLKEM768`.

### Changed

- The terminal client connects to relays only over the hybrid post-quantum TLS group `X25519MLKEM768`. A relay that closes the handshake without an alert, as classical-only servers often do, is reported as probably lacking that group instead of as `tls handshake eof`.
- Messages are larger: a short text is about 3.4 KB in a 1:1 chat and 5.5 KB in a group, and a 128-member group's Welcome is about 2.6 MB.
- An owner can create a group alone and add members later.
- The terminal client's vault, messaging engine, and relay delivery are a library crate, `pigeon-client`, that the `pigeon` command is built on. The command behaves as before. The relay image (0.5.4) includes the new crate's manifest in its build workspace; the relay is unchanged.
- `pigeon-client` keeps no message history. It hands its host each event at least once with a stable id and acknowledges it to the core, and sends the sender's delivery receipt, only after the host acknowledges it ([ADR 0006](docs/adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)). Its contact directory is sealed under its own vault label. The terminal client keeps history in its vault and shows the same messages and receipts as before; it reads a vault written by the previous build.
- `pigeon send` and `pigeon accept` exit non-zero when a message is still queued after 30 seconds. The message stays sealed in the vault and goes out on the next run, as before.
- `pigeon-core` (0.2.4), `pigeon-mesh` (0.3.1), `pigeon-ffi` (0.2.1), `pigeon-client` (0.1.1), the protobuf schema under `proto/`, and the `formal/` models are MPL-2.0 instead of AGPL-3.0-only, so closed apps can embed them ([ADR 0007](docs/adr/0007-the-sdk-path-is-mpl-2-0.md)). The relay and the terminal client stay AGPL-3.0-only. Earlier releases keep their AGPL-3.0-only terms.

### For relay operators

- Deploy the new relay together with the app and terminal client release. On first start it deletes every row an Ed25519 key bound (group registrations, retirement records, coordinator logs, queued pairwise and invite envelopes) and logs only the count. Back up the state directory first if you want a copy.
- Replace `PIGEON_COORDINATOR_SIGNING_SEED_HEX` with a new `PIGEON_COORDINATOR_MLDSA65_SEED_HEX` from `openssl rand -hex 32`. The relay refuses to start while the old variable is set. Never reuse the old seed.
- Configure your TLS proxy to negotiate `X25519MLKEM768`, or the terminal client cannot connect. See [Host a Relay](docs/host-a-relay.md).
- New settings: `PIGEON_RELAY_MAX_INBOUND_BYTES` bounds memory for large authenticated group frames, and the `PIGEON_WELCOME_DROP_*` variables bound Welcome drops. `PIGEON_INVITE_MAX_ENTRY_BYTES` defaults to 87,384 bytes to fit post-quantum join material.

### Fixed

- The app keeps a 1:1 relay message it cannot apply yet because the chat already holds as many messages from a later MLS epoch as it can, and tries it again later, as `pigeon-client` does. Before, the app deleted the relay copy and the message was lost. The FFI reports this case as its own error, `PigeonError.FutureEpochBufferFull`, instead of `ResourceLimit`.
- Unblocking someone by adding their card opens the chat even if they asked to chat again while blocked. Before, the chat stayed closed whenever their member id was the higher of the two, because each side waited for the other. The side that would wait now sends its KeyPackage again; that costs one extra 16 KB KeyPackage whenever two people add each other at the same time.
- A group member whose phone or client was offline while the group changed members, admins, or name can use the group again when it returns. Before, the relay forgot the member's old access as soon as the change landed, and the member could never read the change that gave it new access. The relay now lets replaced access read the group's ordered commits, and nothing else, for one group TTL (`PIGEON_GROUP_REPLACED_CAPABILITY_TTL_SECS`) or 16 later changes ([ADR 0009](docs/adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md)).
- When two admins change a group at the same moment and the relay orders the other admin's change first, the app now takes that change and drops its own, as the terminal client does. Before, the app resubmitted its own change forever and never saw the other one. Make the dropped change again if you still want it.
- Turning off push wake-ups, or a new APNs token, now removes the old token from every one of your relays, even one that was offline at the time. The app keeps the removal across relaunches and retries on each connection until the relay confirms it.
- A nearby device on local Wi-Fi can no longer exhaust memory with oversized frames. The app drops a Multipeer frame larger than one mesh message (256 KiB) before it is queued, and caps the bytes and frames each nearby peer can have waiting.
- Changing relays tells your contacts. The app and `pigeon-client` send your new card inside each chat, and a contact's app or client takes the new relays and keeps your name, verification, and relationship. A card that names anyone but the sender is refused. The app and `pigeon-client` keep reading a relay you dropped until every contact has the new card and the relay is empty, or for 30 days at most, so a message sent there before a contact heard of the move still arrives. The app keeps that list across relaunches, and its notification extension reads those relays too. If the app could not send the new card to every contact, or quit first, it finishes on the next launch without sending a contact the card twice. Moving your identity to a new phone carries the relays still being read, so the new phone reads them too. The app also tells contacts when it stops advertising a relay it found incompatible, and again when that relay works again. Moving your identity keeps the relays you turned off turned off, including the recommended relay.
- A `pigeon-client` host hears of every group change. The client holds a member's view of a change until the relay accepts the member's new access, and it did not tell the host when that happened, so a host waiting for events could miss an addition, an admin change, or a rename until other group traffic arrived.
- Every member of a dissolved group, in the app and in `pigeon-client`, now sees that it was dissolved. Before, only the admin who dissolved it got the event: the core held it for each other member until the relay accepted that member's new access, which a dissolved group never grants.
- A message request reaches someone who reads a relay you do not. The KeyPackage named the relay you deliver to them on, so their answer went to their own relay and the chat never opened; it now names the relays you read.
- The app and `pigeon-client` send the first KeyPackage, and every 1:1 message after it, to every relay on a contact's card, not only the first, so one relay being down does not hold first contact or the chat. A card that only claims a mailbox another contact's key owns cannot redirect that contact's mail.
- In the `pigeon` terminal client, `✓` appears only once the relay has stored a message. Before, a message was marked `✓` as soon as it was queued, even with no relay reachable.
- A join request or reply that the app applied just before it quit is no longer stuck on the relay. The relay sends it again because the app never acknowledged it; the app used to refuse the repeat and reconnect forever, which held up every later envelope on that invite. It now acknowledges it, as `pigeon-client` does.
- Group invites reach relays whose address uses capital letters (`WSS://`) or carries a query (`wss://relay.example/?v=1`). Group messages already used such relays, but invites to them were dropped, so join requests never arrived. Group relays from peers must now use TLS: a group's `ws://` or `http://` relay is ignored instead of carrying group traffic in plaintext.
- The app and its notification service extension answer a relay's mailbox challenge only when the nonce is exactly 32 bytes, as the terminal client and relay already require. Any other nonce closes the connection and nothing is signed.
- You can leave a group without a 1:1 chat with any of its admins, including a group you joined by invite link. The leave travels through the group relay, and any admin who is online commits it. Before, a leave went only to admins you had a chat with, and with none it was refused. A leave still waiting when the group changes is sent again, so it is not lost. Two members leaving at once, or two admins committing the same leave, no longer leave a member unable to apply the group's next change.
- Creating a group with, or adding, someone who is not a contact is refused. Before, the join controls for them were kept undelivered in the core's saved state, where they counted against its pending-work limit for good; the next command now drops any such leftovers.

### Beta status

- The post-quantum release has not been checked on physical iPhones yet: QR scanning, locked-device delivery (running app, cold relaunch, and the notification extension), BLE delivery time, extension memory while spooling a large commit, and ML-DSA-65 timing. See the release checklist in `docs/design/post-quantum-migration-plan.md`.
- `ml-dsa` (RustCrypto) is unaudited and has not yet been run against the NIST ACVP vectors. The MLS suite `0x0051` code points are provisional.
- Pigeon has not received an independent security audit. This beta is not a production-secure release.

**Relay:** 0.5.5 · **Terminal client:** `pigeon-cli` 0.2.0 · **Embedding SDK:** `pigeon-client` 0.1.1 and `PigeonClientSDK` 0.1.0, not yet published.

## [1.5.2] - 2026-11-26 (beta)

### Added

- A [Terminal Client guide](docs/terminal-client.md) covers installing `pigeon`, creating an identity, exchanging contact links with the app, chatting, verifying safety numbers, choosing relays, backups, and troubleshooting.

### Fixed

- New groups finish registering with their relay. Confirming the relay's authorization used a command id longer than the messaging core accepts, so every new group stayed on "Registering with relay" and the app reconnected to the relay over and over. Command ids that could exceed the limit now use a fixed-length digest.
- Direct chats in the chat list sit under their own **Chats** heading. Before, they appeared to belong to the Groups section above them.
- The `pigeon` terminal client can connect to relays when it is built or installed on its own. Before, `cargo install --path pigeon-cli` produced a binary with no TLS crypto backend that crashed on its first `wss://` connection.
- Push wake-ups work on relays that supply their APNs key inline. The relay reads the key from `PIGEON_APNS_KEY_PEM` as well as from a file at `PIGEON_APNS_KEY_PATH`, and names any missing APNs variable at startup. Before, an inline key was ignored and push was silently off, so a locked phone was never woken to collect its messages.

### Changed

- Pigeon builds with Rust 1.100. The relay image (0.5.3) uses the Rust 1.100.0 toolchain, and `pigeon-core` (0.2.3) no longer ships a dependency that only its tests use. The terminal client (0.1.2) needs Rust 1.89 or newer.
- The documentation no longer describes relay direct-message mailboxes as memory-only; they are stored durably, as in 1.5.0.

[1.5.2]: https://github.com/isaiah-harville/Pigeon/compare/v1.5.0...v1.5.2

## [1.5.0] - 2026-11-25 (beta)

### Added

- `pigeon`, a terminal client for any machine (`pigeon-cli/`). It exchanges end-to-end-encrypted direct messages with the iPhone app over relays: contact links, message requests, delivery receipts, and safety numbers. Its identity and history are sealed under a passphrase.
- Messages keep reaching a locked iPhone that is not running Pigeon. On each push, a notification service extension moves the still-encrypted messages from the relay into the phone, so they no longer depend on the relay holding them until you open the app. They are decrypted only after you unlock.

### Fixed

- Authenticating to a group relay no longer re-enters the relay connection while it is being updated, which could crash the app. Groups could still stay on "Registering with relay" until 1.5.2.
- Relays keep stored direct messages across a restart. Before, a relay restart lost every message waiting for a phone that was offline or locked, even though the sender had already been told it was stored.
- A phone coming back online after a long time receives every waiting message at once. Before, it received at most 256 and the rest waited for an unrelated reconnect.
- One direct message the relay refuses no longer holds up every message queued behind it. Sends go out several at a time, a refused one retries on its own schedule, and a stalled relay connection is noticed and replaced.
- Relay frames leave in the order they were sent.
- A running app that locks before its group relay first connects can still authenticate to that relay.
- Long chats scroll and render smoothly. New messages no longer pull you to the bottom while you read older history, the send button meets the 44-point touch target and has a VoiceOver label, blank messages can't be sent, and the **+** button no longer covers the last chat.
- A new chat opens even when its first message was lost or rejected: any later pre-key message from the sender establishes the session, and a replayed pre-key message can no longer open a second session.
- A message request to someone who already added you opens the chat when they reply, instead of staying stuck as a pending request on both phones.
- Scanning someone in person who already sent you a message request accepts the request. Before, the chat looked open but every message you sent was refused.
- A direct message that can never be opened (a bad signature, malformed bytes, a replay, or a stranger with no contact card) is released from the relay instead of being redelivered until it expires. Before, anyone with your public key could fill your relay mailbox with junk and block real messages for up to 30 days.
- Removing a contact and adding them again no longer leaves both of you unable to message each other. The next message from the side that re-added opens a fresh session. Old opening messages can't be replayed to bring back a dropped session, including after you remove and re-add someone.

### Security

- The relay (0.5.1) updates rustls to 0.23.46, rustls-webpki to 0.103.16, webpki-roots to 1.0.10, and tokio to 1.53.3, and moves to rusqlite 0.41, whose bundled SQLite fixes a known vulnerability. The website image (0.2.1) moves from the unmaintained nginx 1.27 base to nginx 1.30.

[1.5.0]: https://github.com/isaiah-harville/Pigeon/compare/v1.4.1...v1.5.0

## [1.4.1] - 2026-10-09 (beta)

### Added

- MLS group chats with shareable public and private invite links, group member and admin controls, relay delivery, and optional local mesh delivery.
- Group relay recovery when the original coordinator is unavailable, with authenticated coordinator receipts and durable client and relay state.
- Owner-confirmed identity move between nearby iPhones. The move transfers identity keys, active pairwise and group state, and group registrations. Saved message history is not transferred; the old phone erases its copy during retirement.
- A pinned **+** menu for New Chat, New Group, and Join Group. The top-right Contacts button opens the contacts list and its QR add-contact action.

### Changed

- Direct-chat protocol state is owned and checkpointed by `pigeon-core`; the Swift app receives typed events and opaque ciphertext through UniFFI.
- Group and pairwise relay paths retry unconfirmed work and preserve durable receive state before acknowledging delivery.
- Startup requires an explicit fresh start when a surviving Keychain identity has lost its local encrypted session state.

### Beta status

- The physical two-iPhone group, locked-delivery, and interrupted-move matrix in [release validation](docs/RELEASING.md) has not been completed for this beta.
- Pigeon has not received an independent security audit. This beta is not a production-secure release.

[1.4.1]: https://github.com/isaiah-harville/Pigeon/compare/v1.3.0...v1.4.1
