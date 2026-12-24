# Several devices and old messages in the Pigeon app

The Pigeon app gets three things that the SDK already gives other apps: several devices
for one person, old messages on a new device through sealed iCloud history, and a
recovery key. The maintainer decided this on 2026-12-23. It ends the rule that the app
stays off iCloud, and keeps the one that nothing readable leaves the phone.

| Unit | What | Needs |
| --- | --- | --- |
| 1 | The app's messages live in the SDK's history, on the phone only | Nothing |
| 2 | iCloud history and the recovery key | 1, and Apple's portals |
| 3 | Link and remove devices | The linking API, and 1 for old messages over a relay |

**2 and 3 can run at the same time** once 1 has merged. They share one new screen, "Your
devices and history", so the first to merge makes it. The parts of 3 that show the link
code and the device list need only the linking API, and can start before 1 merges. The
maintainer's portal work for unit 2 can start today.

## Unit 1: messages move into the SDK's history

### One copy of the truth

Until app 2.6 the app sealed its whole state, with every message, into one file and
rewrote it for each change. It also had its own rules for edits, deletions, and
reactions. The SDK's history has the same rules, is tested against several devices, and
writes one row for each change.

**History is the only stored copy of a message, and its rules decide.** After an event
the app reads the message back from history and shows that. It calls the SDK for
deletions. An ephemeral chat is the exception: history holds none of it, so the app
applies the SDK's `checkMessageChange` to its copy in memory.

**The app keeps the chats in memory, as before.** The chat list, the unread counts, the
photo viewer, and search read them in one pass on each redraw. Search ignores accents,
which the SDK's does not. Moving those to queries would change the interface, which this
unit must not. So the app reads history once at unlock.

Three kinds of things on screen are not messages that history keeps:

| What | Why not history | Where it goes |
| --- | --- | --- |
| Sending, sent, delivered, read; which relay; whether a file is on this phone | True for this device only. ADR 0006 leaves it to the host | A note beside the message |
| "Message request accepted", "Ephemeral disabled", who joined a group, warnings, "You deleted this message" | No person sent them | A note of its own |
| A message that waits for its upload, or that the engine refused | It was never sent | A note of its own, until it is |

**A note is new in the SDK**: bytes that a host files under a chat and an id. The SDK
seals it in the same database as the messages and never reads or syncs it. Matrix's Rust
SDK gives hosts the same thing
([`set_custom_value`](https://docs.rs/matrix-sdk-base/latest/matrix_sdk_base/store/trait.StateStore.html)).
Any app that shows delivery marks needs it, so it belongs in the SDK.

Contacts, chat settings, drafts, and which chats are ephemeral stay in the app's own file.
That file no longer grows with the messages. Files stay in the app's sealed media folder;
unit 2 hands them to history too, because only history's copies sync. Notes never sync, so
unit 2 must also say what happens to a message that history could not hold: it stays on
this phone.

**An ephemeral chat writes no message.** What is said in it stays in the app's memory: no
row, no note, and no text in the SDK's list of sends under way. That stays so after the
chat stops being ephemeral: a reply can't quote it, and a photo that finishes uploading
late isn't recorded. A quote in what a contact sends is recorded, because it doesn't
say where it came from. An edit or a deletion of a message from before the chat became
ephemeral is still recorded, as today. So is the text of an edit that someone makes to an
ephemeral message after the chat stopped being ephemeral: it waits on this phone for a
message that never comes, and goes to no store.

The app's file says which chats are ephemeral. The app hands that list to history each
time it opens, before it reads the first event, and again whenever it ends an ephemeral
chat itself, such as by blocking someone. Contact changes that come with a message are
saved before its ack, even when history already has the message.

### Order of writes

| Step | Durable before the next step |
| --- | --- |
| A message arrives | History has it before the app gets the event. The app writes a note if it needs one, then acks |
| The user sends | A note holds the whole message. The core sends it, history records it, and the note shrinks to "sending" |
| The user sends to a group | The same, but history records it when the group's relay returns it. The note stays whole until then |
| The user sends a file | The note is there before the upload starts |
| The user sends again | The engine sends its copy, or the app sends the message under its old id if history has none |
| A save fails | The app stops messaging and says so, as before. The event was not acked and comes back |

The three locked-phone cases of `AGENTS.md` do not change. The database sits in the vault's
folder, whose files a locked phone can write after the first unlock. The extension touches
neither.

### The move

At the first unlock after the update, the app moves what the old file holds:

1. Read the old file. If it does not open, stop. Nothing changes.
2. Delete any message history that an earlier attempt left. The old file is still whole.
3. Move an app from before 2.6 onto the SDK, as today.
4. Turn on history. Put every message, note, and ephemeral setting in it with one
   `importHistory` call, **one SQLite transaction**.
5. Read all of it back and compare it with the old file, message by message: text,
   earlier versions, deletions, reactions, replies, previews, attachments, marks, times,
   and order.
6. Save the app's file without messages. This is the atomic write that ends the move.

Nothing the user has is deleted before step 6. A crash, a lost battery, or a full disk
before it leaves the old file whole, and the next unlock starts again from step 1. SQLite's
transaction is [atomic across a crash](https://www.sqlite.org/transactional.html), also in
[the write-ahead log](https://www.sqlite.org/wal.html) that the SDK uses, and the SDK
flushes it to the drive. If the phone is full, the unlock screen says so, as today. Relays
connect only after the move, so nothing new arrives halfway.

A message that does not read back the same is kept whole in a note, so an odd old
message never blocks the unlock and is never dropped. The app then compares again. If
anything still differs, the move stops with the old file untouched, and says so.

- **Order.** The app showed messages in the order they came. History sorts by time. Where
  a wrong clock made the two differ, the note says where the message stands. Its
  own time stays true.
- **Ephemeral chats.** What the old file holds of one was written before the chat became
  ephemeral, and moves. Its unsent screenshot and relay notices were in the file only
  until they were delivered. They are left out: the engine has them already.
- **Cleared chats.** What the user cleared does not move. History remembers the ids and
  records no late copy.
- **What the app could not show** stays in the file: chats of contacts from before
  post-quantum Pigeon.

**Progress.** The unlock screen shows the notice it had for the move to 2.6.

**An older app afterwards.** An update from before 2.6 already refuses to run after the
move to the SDK. App 2.6 would open the smaller file and show empty chats, so the
new file has a field that app 2.6 cannot read. It then says that the data could not be
opened and changes nothing. Updating again brings everything back. The App Store does not
offer older versions, so this concerns development and TestFlight builds.

**A phone that moved to another phone** stays readable. If its messages had moved, it opens
the engine only to read history, and never connects. If they had not, it reads the old
file and moves nothing.

### What proves it

Tests on the real engine kill the move at every write, fill the disk, damage the old
file, and compare a random mix of chats before and after. Fixtures that released 2.4.0,
2.5, and 2.6.2 apps wrote are updated in one step.

## Unit 2: iCloud history and the recovery key

**Built, and hidden until the portal work below is done.** The entry in the menu shows only
in a build whose `Info.plist` names the CloudKit container, and a check keeps that name and
the entitlement together. A [draft for the privacy policy](icloud-history-privacy-draft.md)
waits for the maintainer.

### Settings

One new screen, **Menu > Devices and history**. Everything is off until the user turns
it on.

- **Keep history in iCloud**, off. The text above the switch: "Pigeon encrypts your
  messages on this phone and keeps a copy in your iCloud. Your other devices with the same
  Apple Account can read them. Apple can't, and neither can we. Anyone who can use one of
  those devices can." It then syncs the old messages and shows how far it is.
- **Recovery key**, offered once iCloud history is on. The app shows the 56 characters once
  and asks the user to type them back.
- **Last synced**, and one line when something is wrong.

The first sync also gives history a copy of each photo and file on the phone. The app says
how large that is before it starts. Each copy takes the same space on the phone once more.
Files follow the messages, 20 at a time, and stop while less than 500 MB would stay free.

The switch is saved on the phone before anything else happens. "Off" shuts the store at once,
also in the middle of a sync. A deletion that was cut short goes on at the next launch.

### A new phone

After onboarding, before the first chat, the app asks: **"Do you have old messages?"** with
"Get them from iCloud", "Use my recovery key", and "Not now". The first turns history on and
waits for the key from iCloud Keychain. After a minute without it, the app offers the
recovery key. The second shows the date of the backup before it restores anything. A
restore brings messages, people, and files. It brings no identity: the user adds people
again, and nobody is marked verified.

A restored chat needs a contact to stand under. `historyContacts` gives the names and
cards, so the app shows those chats read-only with "Add contact". They stand under "Old
Chats" in the chat list, and search finds them. Adding the contact sends a message request, and
the old messages then stand in that chat. A group stays read-only until someone there adds the
user again. The question is saved on the phone, so it also comes back after a crash, and iCloud
history stays off until the user picks one of the first two answers and agrees.

If someone in an old chat sends a request to the new phone, the old chat stays, whatever the
user answers and also when the request expires. Blocking them deletes it, and says so.

A restore writes a little to iCloud before it reads. If iCloud is full, the app says so, and the
messages come once there is room.

### When something is wrong

| State | What the user reads | What the app does |
| --- | --- | --- |
| No iCloud account | "Sign in to iCloud in Settings to keep your history there." | Waits |
| `waitingForKeys` | "Waiting for your key from iCloud Keychain. Check that Passwords & Keychain is on." | Keeps new messages, makes no weaker copy |
| `full` | "Your iCloud storage is full." | Tries again after the next message |
| `otherAccount` | "This iPhone is signed in to another Apple Account. Copy your history there?" | Uploads nothing until the user agrees |
| `erased` | "Your history was deleted from iCloud. Upload it again, or turn this off?" | The same |
| `busy`, `unavailable` | Nothing | Tries later |

No state stops messaging. **Deleting a message or a chat while iCloud history is on deletes it
from iCloud and the user's other devices too**, and the app says so before it does.

### Turning it off

The app asks two things apart: **stop syncing**, which leaves the copy in iCloud for the
user's other devices, and **delete from iCloud**, which deletes it for all of them and
keeps what is on this phone. The SDK today deletes the store only with all history, here
too. Unit 2 adds a call that empties the store alone. Clean Slate asks the second
question as well, and deletes from iCloud first: if that fails, it erases nothing, because
the phone is what knows that a deletion is not finished.

### Where the backup lives

**In the user's own iCloud, and nowhere else.** Pigeon has no server, and a relay deletes
what it holds after 30 days, so neither can keep a backup. The recovery key replaces iCloud
Keychain, not iCloud: it opens the history when Keychain is off or every device is
lost, but the user must still sign in to the Apple Account that holds it.

**Someone without iCloud gets no backup.** The app must say so plainly and not offer a key
that opens nothing. They still have old messages on each device, and a linked device can
get them from an older one over the relay (unit 3). If every device is lost, so are the
messages.

This is how WhatsApp describes its own encrypted backup: it lies in the user's cloud account,
under a passkey, a password, or a 64-digit key
([WhatsApp](https://faq.whatsapp.com/490592613091019)). A backup on servers of our own
under a recovery key would need a server that Pigeon does not have.

### What it needs

| Step | Who |
| --- | --- |
| Create the container `iCloud.com.isaiah-harville.Pigeon.history`, for history alone | **Maintainer**, developer portal |
| Turn on iCloud with CloudKit for the app's App ID, and renew its provisioning profiles | **Maintainer**, developer portal |
| Entitlements `com.apple.developer.icloud-services` and `com.apple.developer.icloud-container-identifiers`; the `remote-notification` background mode. Push and the shared Keychain group are there already | Unit 2 |
| Sync a message, a file, and a recovery key once in a development build, so that CloudKit makes the three record types | **Maintainer**, on a phone signed in to iCloud |
| [Deploy the schema](https://developer.apple.com/documentation/cloudkit/deploying-an-icloud-container-s-schema) to production, and check that all three types are there | **Maintainer**, CloudKit Console |
| The [two-device checklist](../pigeon-client/icloud-history.md#check-it-on-two-devices), then again with TestFlight | **Maintainer**, two devices |
| Privacy policy: what goes to iCloud, that it is off by default and sealed, what Apple can still see, and how to delete it | [Unit 2 drafts](icloud-history-privacy-draft.md), **maintainer** publishes |
| [App privacy answers](https://developer.apple.com/app-store/app-privacy-details/). Apple counts data as collected when the developer or a partner can reach it for longer than it takes to serve the request. We can reach neither the private database nor the key, so the answers likely stay as they are | **Maintainer** decides, App Store Connect |
| Encryption questionnaire for that build | **Maintainer**, App Store Connect |
| `one-door-to-icloud` in `xfmt.toml` lets only one file of the app name `PigeonCloudHistory` | Unit 2, done |

Never rename the container or a record type after release: CloudKit cannot delete either from
production.

## Unit 3: linking and removing devices

The app has these screens, and `DeviceLinking.isOn` keeps them hidden until groups can take out
a removed device. [Linked devices](../pigeon-client/linked-devices.md) describes the calls.

- **Your devices**, a list in Devices and history: this device first, each with its name
  and when this phone first saw it, because the SDK knows no date.
- **Link a device.** After "I already use Pigeon" the app asks "Will you keep using your old
  phone?" and then links or moves, because a linked phone can't take a move. The new device
  shows a QR code before any contact is added. The old one scans it on a screen of its own and
  shows a code, which the user types on the new one. The old one then names what it is about to
  allow and asks for Face ID. A device without a camera shows the QR code instead. A device the
  user already holds makes the decision.
- **Old messages.** The step after linking offers iCloud, if the build has it, and "Get Them
  from My Other Device". Only the second makes the old device ask "Send old messages to this
  device?", with a code on both to compare and Face ID to approve. One approval sends up to
  256 MiB, and a file only while a relay still has it, at most 30 days. The app says so.
- **Remove a device.** One confirmation that says what happens: contacts stop sending to it,
  and it keeps what it already has. The devices that it linked go too, unless the user keeps
  them. An older group that it owns can't drop it, and the app says so before and after. Where
  another of the owner's devices is in the group, the app offers to upgrade it, and otherwise to
  make a new group with the same people. It lists the groups whose invite links the device may
  know and offers to revoke those that this phone made. The app then
  calls `rotateHistoryKey`, and sends iCloud nothing until that worked. With iCloud history on,
  it tells the user to remove the device from their Apple Account as well.
- **In a chat**, a line says when a contact adds or removes a device.
- **In a group that holds people**, the member list shows each person once, with their devices
  below. What an admin does there reaches the whole person. "Not confirmed" marks devices that
  only an admin has said are one person's, until one of them says so too.
- **Upgrading an older group.** The owner's group settings offer it and ask first. The chat then
  tells every member that the group is about to be replaced, and the device that started it
  shows whom it waits for and can cancel. The app reads `groupUpgrade` with the groups, after
  the events. Afterwards the old chat stays to read, a link to the new group stands where the
  text field was, and the new chat links back. Both name who was left out. The new group is
  muted, pinned, and without read receipts if the old one was.
- **Someone whose Pigeon is too old** can't be added to a group that holds people. A line in the
  chat says so and offers a new group with everyone and them. It shows on the phone that tried,
  because only that one gets the event. The client gives the reason in words, not as a type, so
  the app looks for them, and a test against a real relay fails if they change.

A chat with a contact who has several devices is one chat. It has the member id of their
device as its name until they link a second one, and the person id after that.
`conversationRenamed` says so, and the app then moves the contact, the messages' notes, the
settings, and an open draft to the new name before it acks. A second move changes nothing, so
one that a crash cut short is done again. History moves its own messages.
Until the app is built to link devices, it does not ask the SDK to read device lists, so no
chat moves. Synced history can name a person sooner, when another of the user's devices
knows of the second device. Each message then stays in the chat of the contact this phone
has.

What the user does on another of their devices shows in the same chat as their own: messages,
edits, reactions, and what they have read there. The app follows a request they answered and
someone they blocked there too. It marks nobody verified because another device did. This
device never sends such a message again, since only the one that wrote it knows whether it
arrived. A message from an ephemeral time that has ended isn't sent again either once the user
has a second device, because that device would keep it.

**The phone-to-phone move stays.** It moves the identity and ends the old phone. Linking
keeps both.
