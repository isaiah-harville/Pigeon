# Old messages on a new device

Issue #263, unit D1. This page is part of the
[multi-device design](multi-device.md), which defines its words and lists the
systems it follows. The decision is
[ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md).
D4 is built: the entries, the merge, deletion, the copy on this device, and the
exchange with a store, in `crates/pigeon-client/src/history/`. So is D5, the iCloud
route, in `sdks/swift/Sources/PigeonCloudHistory/`. It has not run against real
iCloud. D9, the approval, is built in `crates/pigeon-client/src/client/approval/`, and
D10, the recovery key, in `crates/pigeon-client/src/history/recovery/`. The guides for a host are
[Keep message history](../pigeon-client/history.md) and
[Keep history in iCloud](../pigeon-client/icloud-history.md).

One entry format and one merge serve all three routes.

| Route | Key comes from | Entries come from | First in |
| --- | --- | --- | --- |
| Sealed iCloud history | iCloud Keychain | The host's CloudKit private database | D5 |
| Approval | A tap on an older device | That device, over the relay | D9 |
| Recovery key | The user | Storage the host supplies | D10 |

A host turns on any of them. With none available, a new device gets new
messages only.

## Entries

A *fact* is one thing that happened, such as a message or an edit. A device keeps
facts in memory only. What it writes anywhere is a sealed entry.

```rust
/// The only history type that can be serialized. It has no plaintext field.
struct SealedEntry { name: EntryName, key_id: HistoryKeyId, bytes: Vec<u8> }

/// Plaintext, private to the client. It implements no serialization trait.
enum HistoryFact {
    Message(..), Edit(..), Reaction(..),
    Deletion(..),          // by the sender, for everyone
    Media(..),             // history's own copy of an attachment
    ReadUpTo { .. },       // one per chat
    Contact(..),           // one per contact and device; never above "vouched"
    GroupName { .. },
    Removed(..),           // messages this person removed, by fact id
    HistoryDeleted { .. },
}
```

- **Keys.** HKDF-SHA-256 derives three keys from each history key, for sealing,
  names, and the database's index.
- **Sealing.** XChaCha20-Poly1305 with a random 24-byte nonce. The associated data
  is `"pigeon.history-entry.v1" || key_id || name`. `bytes` starts with a format
  byte.
- **Padding.** To a power of two, at least 256 bytes and at most 256 KiB.
- **Fact id.** The first 16 bytes of SHA-256 over a domain string, the kind of
  fact, and what names it. A message is named by its group if it has one, the
  device that sent it, and its message id without regard to letter case. A member
  who copies another's message id names a different message.
- **Entry name.** The first 16 bytes of HMAC-SHA-256 over the fact id. A store sees
  no message id or chat id. Two devices that write one fact under one key use the
  same name. After a rotation a fact can have one name under each key, so a
  deletion removes all of them.
- **Attachments.** History seals its own copy under a fresh key, in the chunk
  format of [attachments.md](attachments.md), when the host hands it the bytes. The
  copy shares no bytes with the relay's, so nobody can match the two stores. A
  photo therefore outlives the relay's 30 days.

**A 1:1 chat is named by `PersonId`**: `Account` once a device of the person has
proved its account, and `Device` before that. Nothing is rewritten when a chat gets
its account. A `Contact` fact says that the device joined the person, and every
read takes the chats of one person as one (`history/people.rs`). The name is not
part of a message's fact id, so devices that name a chat differently still write
one message.

### How facts combine

A device holds the union of the facts it has seen, by fact id. A deletion beats
what it names, whatever order they arrive in.

Two devices can hold different copies of one fact, because each writes down when
it got a message. The copy with the earlier time wins, and the bytes break a tie.
A read mark or a name takes the latest instead. A device writes its copy to the
store only when that copy beats the one there, so devices stop writing once they
agree.

- **What this device received itself stands.** An import can move its time
  earlier. It cannot change its text. If the import has other words under the same
  id and came more than 15 minutes earlier or later, history keeps both as two
  messages.
- **An edit or a deletion is checked twice** against the original's sender: when it
  is recorded, and again when it is imported. In a chat with an account, any device
  of the sender's person may make it. It is written down as a change by the device
  that sent the original, so an import checks for that one device. The time limits of ADR 0014 apply both
  times.
- **A change can arrive before its message**, as on a new phone whose history is
  still on its way. It waits, and applies only to a message from the same sender.
  Its time limit cannot be checked then. A change that another of the author's
  devices made is lost if it comes first, because nothing yet says who sent the
  original.
  At most 1,000 edits and reactions, and 10,000 deletions, wait from each device of
  a contact.
- **Imported messages keep a mark** that says whether they came from the store or
  from a named device.

### Time limits on changes

A contact may edit a message for 15 minutes and delete it for 24 hours
([ADR 0014](../adr/0014-message-changes-and-presence-ride-in-mls.md)). A user's
devices can get one message at different times, so they can judge a change
differently. **The time counts from the earliest copy that any of the user's devices
has.** Each device judges a change again when it learns of an earlier copy
(`history/late.rs`). That time only moves back, so a change that is too late stays
too late, and devices agree once each has the same facts.

| Found too late | What devices do |
| --- | --- |
| An edit | They keep it sealed and never show it. It goes when the message does. |
| A deletion | They drop it. A device that still has the message gives it back to the store, with its changes and attachments. A device that had deleted its copy takes the message from there. |

The device that recorded the deletion had removed the message from the store. So a
sync removes nothing before it has read the store to the end, and it sends the
deletion again after the removal. Whoever wrote the message in between then reads the
deletion and gives the message back.

The limits never apply to what the user deletes, for everyone or only for
themselves. A deletion by the user beats one by the contact.

**One id for two messages.** Pigeon never does this, but another client could. If the
words differ and came more than 15 minutes apart, history files the later ones as a
message of their own, at their own time. The earlier message keeps its id and words, and
it never shows a photo of the later one. A new device can lack the photo if the later one
was written over it in the store. The later message gets an id that is a hash of the old id and its words, so every
device picks the same one. Edits are filed apart in the same way, however close they
came. Within 15 minutes each device keeps the words it got, with their own time, so
devices can differ there.

Deleting a message for the user also names the hashed id, so the words go wherever they
are filed. If the device knew only one of the two messages, the other can go too. If it
showed only the notice of a deletion, it no longer had the words, and they can stay where
another device filed them apart. Changes from the contact name the old id, so they apply
to the earlier message.

What this costs:

- A change that was in time for its sender is refused if it reaches the user's devices
  after the limit, counted from the first device that got the message. ADR 0014 accepts
  this for one device.
- The devices' own clocks count. If one is hours ahead or behind, a change near the limit
  can be judged wrongly, but alike on all devices.
- A device with an older version of the client still shows a change that is too late.
- A deleted message comes back only if a device or the store still has it. If the only
  one that had it is lost before it can answer, only the notice is left.
- What one device tells another ([below](#approval-on-an-older-device)) is no proof of a
  time. It never overrules the date of a copy from the sender or the store. **So the
  limits are not always enforced for a message that a device
  knows only from another device**, in an app without a store.

Older entries in the store are read and judged the same way. The entry of a kept
attachment has a new optional field, a hash of what was copied. It keeps a photo with its
own message. An older client ignores it, and a copy from an older client has none.

**Precedent.** Matrix has [no time limit](https://spec.matrix.org/latest/client-server-api/#event-replacements)
on edits, and gives each event an id from its server. Signal has limits, and each
device [compares the times](https://github.com/signalapp/Signal-Android/blob/main/app/src/main/java/org/thoughtcrime/securesms/util/MessageConstraintsUtil.kt)
that Signal's server gave to the message and the change. All of a user's devices see
the same two times. Pigeon trusts no relay for a time, so it uses the devices' own. We
know of no precedent for that, for taking back a deletion, or for filing a reused id as a
second message.

### The copy on this device

It is an SQLite database, `history.sqlite3`, in the vault directory. Its entries
have the same format under a key derived from the open vault. That key does not
sync, and it stays in memory while the vault is open, so recording works on a
locked device. A history key that a locked device cannot read delays only the
exchange with the store.

Rows are found by keyed tags, for example of a chat and a day. Someone with the
file and no key sees how many rows there are, their padded sizes, which ones share
a chat and a day, and the order they were written in.

Reading opens one day at a time, newest first. Search opens messages newest first
too, and each call stops after about 20,000, so a long search never holds the
client for long. Measured on an M5 Pro in a release build, with 1,000,000
messages over ten years, half of them in one chat:

| What | Time |
| --- | --- |
| The latest 50 messages of the chat with 500,000 | 0.3 ms |
| The list of 101 chats | 5 ms |
| The 50 newest matches of a common word | 26 ms |
| One search call that finds nothing | 0.17 s |
| Finding a word that only the oldest message has, in 50 calls | 8.4 s |
| Recording one message, flushed to the disk | 3 ms |
| Taking in all 1,000,000 entries | 84 s |
| Clearing the chat with 500,000 | 21 s |

The first four and the recording are medians of 21 runs with the file cached and
other jobs on the machine. The rest ran once. The flush takes nearly all of the
recording time: 0.07 ms without it. The database is 458 MB. The
`a_million_messages_over_ten_years` test repeats this. Nothing was measured on a
phone.

### Recording

The client records a message before it hands over the event
([ADR 0006](../adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)).
A crash before the host's `ack` brings the event back, and recording it again
changes nothing. For what the user sends, the client first notes the command in
the database, then runs it in the core, then records the message and drops the
note, in one transaction. If a crash comes between, the client runs the command
again at the next start. The core recognizes one that it already ran.

`resend` records nothing on this device. History already has the message if it keeps it,
and one from an ephemeral chat stays out. A copy for the user's other devices is recorded
there.

`export_state` does not carry history. The new device reads it from the store. An
exported client finishes no interrupted send unless the export is cancelled.

Delivery and read marks on the user's own messages are not history. A host that
shows them keeps them from the events.

## Deleting

| Action | What happens |
| --- | --- |
| Delete for me, or clear a chat | The entries and their media are removed from every store. A `Removed` entry stays, so an offline device cannot bring them back. |
| Deleted for everyone | The same, and a `Deletion` entry stays in the message's place. It shows "This message was deleted". |
| Ephemeral chat | Nothing new is written to history. An earlier message can still be deleted. If timed messages are added later, they are left out too. |
| Empty the store | The store is emptied and the recovery key closed. Each device keeps its history and sends only what it records later. The history keys stay, because devices send everything again when one is gone. |
| Delete all history | The store is emptied and every history key is replaced. Only `Removed` entries and one `HistoryDeleted` entry are left, under the new key. |

**A clear names the messages it removes, not a time.** Someone can write a message
before the user clears the chat and have it arrive after, because their phone had
no signal. A clear up to a time would drop that message unseen. The cost is 32
bytes for each message removed, or 16 for the user's own.

**Deleting everything leaves entries behind.** The first version of this design
removed those too. A device that was offline would then have uploaded its copy
again. On that device, `HistoryDeleted` removes what it had recorded by then, by
its own clock.

Deleting asks CloudKit to delete a record. This design did not check how long
Apple's own copies last. They hold only sealed bytes. On the device, SQLite
overwrites deleted rows and the log is emptied. Flash storage may still keep old
copies of a block.

## What a hostile store can do

The store can be iCloud, a host's server, or anyone who can write to either.

| The store | Result |
| --- | --- |
| Reads, changes, or invents entries | Nothing opens. The sync counts it as refused. |
| Files an entry under another name or key id | It does not open. |
| Repeats or reorders entries | Nothing changes. |
| Says that an entry was removed | Nothing. Only a sealed entry deletes from a device. |
| Returns a deleted message to a device that saw the deletion | It stays deleted. |
| Withholds an entry | The message is missing on a new device. **The SDK cannot detect it.** |
| Withholds a deletion and returns the deleted message | **A new device shows the message.** A device that saw the deletion does not. |
| Returns an old read mark, name, or contact | **A new device shows the old one.** |

Whoever holds a history key can also write entries under it. A removed device that
still reaches the store can add false messages, and can delete, on the person's
other devices. It cannot change the text of a message that a device received
itself.

## Sealed iCloud history

Checked against Apple's documents. None contradicts this route.

| Question | Answer |
| --- | --- |
| Is iCloud Keychain end-to-end encrypted by default? | Yes, [with or without Advanced Data Protection](https://support.apple.com/guide/security/sec973254c5f/web). |
| How does a new device join it? | [An existing device sponsors it](https://support.apple.com/guide/security/secure-keychain-syncing-sec0a319b35f/web), or the user [recovers it](https://support.apple.com/guide/security/secure-icloud-keychain-recovery-secdeb202947/web) with the account sign-in, an SMS, and a device passcode. [Ten tries](https://support.apple.com/guide/security/escrow-security-for-icloud-keychain-sec3e341e75d/web) are allowed. |
| Can an app sync its own item? | Yes, with [`kSecAttrSynchronizable`](https://developer.apple.com/documentation/security/ksecattrsynchronizable). A `ThisDeviceOnly` item cannot sync. |
| Can Apple read CloudKit's encrypted fields? | The keys are the user's alone [only with Advanced Data Protection](https://developer.apple.com/documentation/cloudkit/ckrecord/encryptedvalues), which is [optional](https://support.apple.com/guide/security/sec973254c5f/web). The SDK seals entries itself for this reason. |
| What if iCloud Keychain is off? | Items [stay on the device](https://support.apple.com/109016). |
| Can Apple read the key from an iCloud Backup? | The backed-up keychain is locked to a key [Apple does not know](https://support.apple.com/guide/security/security-of-icloud-backup-sec2c21e7f49/web). Apple's page does not mention synced items by name. Apple's own Messages app puts its key in the backup by default. The SDK does not. |
| Do iPhone and iPad apps on a Mac share the item? | They use the [data protection keychain](https://developer.apple.com/documentation/technotes/tn3137-on-mac-keychains), which iCloud Keychain syncs. Not yet tried on hardware. |

**The key.** Each history key is 32 random bytes with a random id and a creation
time. A key's time is always later than the newest one known, so a slow clock
cannot make a new key lose. It is one generic-password item, synchronizable,
`WhenUnlocked`. Entries
that arrive while the device is locked wait in the local store and are uploaded
after unlock. Items are added, never changed, so two devices that each make a
key at the same time end up with both. Everyone writes with the newest, and the
lowest id breaks a tie.

**Does this fit the invariant?** `AGENTS.md` bars long-term private identity
material from iCloud. The history key is not identity material. It signs
nothing, opens no chat, and proves nothing to a peer. Every other key stays
`ThisDeviceOnly`. The `only-history-keys-sync` check in `xfmt.toml` allows a
synchronizable item in one file only.

**The store.** The Swift package ships `CloudHistoryStore` in a library of its own,
`PigeonCloudHistory`, so an app without it needs no iCloud entitlement. The host
passes a container identifier and writes no storage code. The guide asks for a
container that holds nothing else, so the history never meets a host's SwiftData
models. A test fails if known plaintext, a name, an id, or a key reaches the store.

**It calls `CKDatabase` directly, not `CKSyncEngine`.** The first version of this
design named `CKSyncEngine`. That class keeps its own cursor and its own list of
pending changes, and hands over changes when it chooses. The client already has
both, saved in one transaction with the entries, and asks for changes when it is
ready. Two copies of each could disagree after a crash. The cost is that nothing
schedules a sync, so the host calls it: at launch, on a silent push, and after
it recorded something.

**One zone for each app account.** The zone's name has a hash of the host's name for
the account, so two accounts on one Apple Account stay apart. Someone who sees the
name can confirm a guess of a short or public account name.

**Writes.** The last writer wins (`allKeys`). That is safe because a record's name is
its fact's, and every device picks the same one of two copies of a fact. A device
that reads the losing copy from the store writes its own again. `put` succeeds only
when every record was saved. The store splits a request that iCloud finds too large,
and keeps the pause that iCloud asks for.

**What CloudKit still shows Apple:** how many entries exist, their padded
sizes, when each was saved and changed, the key id on each, and which iCloud
user owns them. Attachments are records of their own type, so Apple also sees how
many pieces there are and their sizes. That gives the rate of messages, but no text,
name, chat, or attachment type.

| Case | Result |
| --- | --- |
| iCloud Keychain off, or a different Apple Account | New messages only |
| Entries exist but their key has not arrived | The device writes locally, makes no new key, and reports `waiting_for_keys`. When the key arrives, it reads the store again from the start. |
| The user switches Apple Accounts | Upload stops, also after a relaunch and in the middle of a sync. The SDK reports `other_account`. The app must ask before it uploads old entries to the new account. Deletions that had not reached the old account never do. |
| The user deletes the history in iCloud settings, or resets their encrypted data | The SDK reports `erased` and uploads nothing. The device keeps its copy until the app has asked. Apple's guide [says to ask](https://developer.apple.com/documentation/cloudkit/encrypting-user-data) after a deletion, but to upload again after a reset. The SDK asks in both cases. |
| The history zone was never made, or was made again by another device | It reads as empty, or from its start. The first write makes it. What this device sent before is not sent again. |
| The user resets iCloud Keychain, or turns it off and removes its items | Devices make a new key and upload their local copies again |
| iCloud is full | Entries stay local, and the SDK reports `full` |
| iCloud drops or withholds entries | Messages are missing. The SDK cannot detect it. |

### What removal cannot do

When a device leaves the list, a remaining device makes a new history key for
new entries. Old entries keep their key, because the removed device already had
them. The new key stops a device that has also left the Apple Account. It does not stop one that
is still signed in, because iCloud Keychain sends it the new key too. An honest
client stops and erases itself. A stolen, unlocked phone need not. An app must
tell the user to remove the device from their Apple Account as well.

## Approval on an older device

A device N is new to a device E if E saw N on the person's list after itself. E
gives old messages to N when all of this holds, checked again before each bundle:

- The directory lists both. Each named the account itself, and no older device
  rejected either ([who counts](multi-device.md#not-mine)).
- E was there before N. Two devices that came in one list are of one age, so
  neither asks the other.
- The user approved N's member id on E, after comparing the codes.

A ghost is new to every real device, so it can approve nothing for them.

1. N's host calls `ask_for_old_messages` with a name and a model. N sends each
   older device a commitment:
   `SHA-256("pigeon.device-approval.commit.v1", N, E, nonceN)`, where N and E are
   the two member ids.
2. E answers with `nonceE`. N reveals `nonceN`, and E checks the commitment.
3. Both compute the code with HKDF-SHA-384 over both nonces, with
   `"pigeon.device-approval.code.v1"`, both member ids, and the person id as info.
   Its first 39 bits are three numbers from 1000 to 9191.
4. E raises `HistoryApprovalWanted`, and N `HistoryCodeReady`. The user compares the
   screens and taps **Approve** on E.
5. E tells the person's other older devices that the user answered, so they take
   their prompts away. That approves nothing there.
6. E seals its history in bundles under a key made for this transfer, uploads each as
   an attachment to N's mailbox, and sends the pointer and the key in its chat with
   N.

The notes travel as quiet messages between two of the person's devices. Each waits 2
to 30 seconds, as every message between own devices does, so the code takes one to
two minutes to appear.

**Only the device where the user tapped sends.** The first version of this page had
each device keep a set of members it trusts with history, and pass an approval on
to its set. Then one mistaken tap, or one stolen device, makes every device send.
Signal's link-and-sync and WhatsApp's history sync also send from the one device
that the user holds. If E is lost before it finished, the user approves N on
another device.

**The directory cannot swap the key.** The prompt, the code, the approval, and
the encryption all use the member id that MLS authenticated. A different key is a
different device with its own prompt. The commitment stops an attacker from
trying keys until the code matches. A six-digit code made from the key alone was
matched in 187,511 tries, in under four minutes on one core. With the
commitment, one try succeeds about once in 2^39. A ghost learns the code before it
opens its commitment, so the user never sees its bad tries. E therefore answers at most
five commitments a day from one device. A ghost that is listed as older can make N start
over by sending another challenge, and N does that five times a day too.

**Each nonce is used once.** N opens its commitment for one challenge. When E sends
another one, because it forgot the first, N starts over with a new nonce. When N
sends another commitment, E starts over too, and an approval ends. ZRTP
(RFC 6189) and Matrix's short authentication strings commit first for the same
reason, and the three numbers are Matrix's decimal format.

The prompt shows:

> **Send old messages to "Sam's iPad"?**
> iPad, added today at 14:02.
> Approve only if this code is on its screen: **4821 7730 1956**
> [Approve] [Not now] [Not mine]

The name and model are what the new device claims. The screen says so.

| Case | Result |
| --- | --- |
| Not now | Nothing is sent, and a transfer that runs stops. E takes back the notes that no relay has yet. At most four bundles that a relay has still arrive. The device stays in `pending_approvals`, where the user can approve it later. |
| Not mine | [Rejects the device](multi-device.md#not-mine). Old messages are never offered to that key. |
| Ignored | The prompt stays. It never turns into an approval. |
| Every other device is offline | N has no code to show and says "Open the app on another device to get old messages". It asks again after a day. |
| N is offline | `pending_approvals` has N without a code, and approving it fails, until N answers. No event comes before that. |
| N was removed before the tap | Approving needs E's own device list to be at most ten minutes old. If N is not on the new one, the prompt closes. |
| N is removed during the transfer | E stops before the next bundle. N keeps what it has. |
| N is removed and later listed again | It needs a new code and a new approval, even if E never saw the list without it: the list says when N was added. |
| No other device exists | No old messages by this route |

### The transfer

| What | Sent |
| --- | --- |
| Messages, with their edits and reactions | Yes, newest first |
| Read marks, group names, and E's contacts | Yes, first. A contact brings no trust and joins no chats together. |
| Messages that E records while the transfer runs | Yes, last. N gets read marks and names that change meanwhile like any device. |
| Ephemeral chats | Nothing, also no earlier message or read mark |
| Deleted messages and the entries that say so | No |
| Kept copies of attachments | No. N fetches an attachment while its relay has it. |
| History keys, and every identity, MLS, vault, and relay key | Never |

Facts keep their format. A bundle holds about 900 KiB of sealed entries, so it fits
one relay blob, and it is a blob for N's mailbox like any attachment. A relay sees
the number and size of the bundles. One approval sends at most 256 MiB. A mailbox
has 1 GiB on a relay, for everyone who writes to it.

Each approval has a random id, and E numbers its bundles from 1. It keeps at most four
on the way, and saves where it goes on after each one. N takes them in order, writes a
bundle to history in one transaction, and then says which one it has. If a relay lost a bundle, N says so and
E makes it again from the same place, up to five times in a row and then once a day. A
bundle that N cannot read, because a newer version wrote it, is told of again each day
too. A crash repeats at most one step, and taking a bundle in again changes nothing.
A bundle note of an ended approval is ignored, unless N left the list in between.
If the user clears more than the 64 newest entries on E in the middle of a transfer,
messages that E records right after can be missing on N.

N has no proof that E tells the truth, so what E says counts only where N knows nothing
better:

- What N received itself, or read from the person's store, stays. When either arrives
  after E told of the same message or name, it replaces what E said, with every change
  that E added.
- N applies an edit or a deletion from E only to a message that E itself handed over.
- An edit, deletion, or reaction that arrives live goes to the message that N received,
  if there is one with that id. Otherwise it waits on N until a better source brings the
  message. The usual rules then decide by that source's date
  ([ADR 0014](../adr/0014-message-changes-and-presence-ride-in-mls.md)). Until then it shows on what E told if it was in time by
  the date that E gave.
- If a contact sends a message with the id of an old one, it takes the place of what E
  told, as the word of the sender.
- What N deleted stays deleted, and N takes nothing for a chat that is ephemeral on
  N. Deleting all history on any device deletes these messages too.
- A name or card from E is not used for anyone that N or the store knows.
- N refuses times before 1970, and reads later ones than now as now. It keeps at most
  10,000 contacts on the word of other devices.
- Messages keep the mark `Device`. N never puts them into the person's store, and
  nothing E says removes an entry there. Other devices would take them from there as the
  person's own.

The last point has a cost. If E is an Android phone and N the first iPhone, the
messages from E are not backed up to iCloud.

One gap remains. A ghost can pretend to N that it is an older device and send N
false old messages. It learns nothing, and the user sees codes that differ, but N
has no button to refuse. Imported messages carry the mark described above.
[`formal/device_approval.pv`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
proves the rest and finds this one.

## Recovery key

Built in `crates/pigeon-client/src/history/recovery/`. The backup is the history store
itself. Beside the entries, the store keeps one small *recovery copy* for each device:
that device's history keys, sealed to the recovery key.

- **Format.** 32 random bytes and 3 check bytes, as 56 Crockford base32
  characters in groups of four. The check bytes are the start of a SHA-256 over a
  domain string and the key. That is 256 bits, which leaves 128 against a quantum
  search. The SDK makes it. A user cannot choose one.
- **Three uses, three values.** HKDF-SHA-256 derives the seed of an ML-KEM-768 key pair,
  a MAC key, and a public id. The seed goes to the HPKE `DeriveKeyPair` that invite
  mailboxes use. An earlier version of this page used the key itself as the seed.
  [RFC 9180, 7.1.3](https://www.rfc-editor.org/rfc/rfc9180.html#section-7.1.3) says that
  input must not be used for anything else. Devices keep the public half, the MAC key,
  and the id, and forget the key after showing it once. They use a new key only once the
  user typed it back.
- **Copy.** The history keys are sealed with HPKE, info `"pigeon.history-key.v1"`. HPKE
  in base mode does not say who sealed something, so an HMAC-SHA-256 covers the whole
  copy: the id, the name, the date, and the sealed keys. Without the MAC key nobody can
  make a copy that a restore takes.
- **Two ways to use it.** With `HistoryOption::Store` the devices already share history
  keys, and the public half and MAC key travel the same way, in a format that older
  clients skip. With `HistoryOption::Backup` they share nothing. Each device seals its
  own history key, writes to the store, and reads it only while it restores. Nothing is
  sent before the user confirmed a key.
- **Rotation.** When a device leaves, the others make a new history key and seal
  it to the same public key. The user keeps the same recovery key.
- **Replacement.** The device first stores its copy for the new key, then a MACed
  notice that the old one is closed, then deletes every copy for the old one. Then it
  makes a new history key and seals that to the new recovery key only. Every other device
  makes one too when it hears that the old key is closed. A device reads
  the history keys before the copies, so it never seals a newer key to a recovery key
  that is already closed. If two devices each made a recovery key and share keys, the
  newest wins.
- **Turning off.** The same notice, then the copies go. With `HistoryOption::Backup` the
  entries go too, unless another device has a backup there under another key by now.
- **Restoring.** The device makes a new history key first, then takes the ones in the backup,
  dated before it, and reads the store. No device ever writes with a restored key. So whoever planted a key in the backup learns nothing
  new. Labyrinth names that limit ("Epoch Integrity"). A restore brings back no identity,
  MLS state, or trust: contacts are listed as on [any new device](#losing-every-device).
- **Deletions.** They are entries like any other, so what was deleted stays deleted. A
  copy also carries the last "delete all history", for a device that does not read the
  store.
- **Rollback.** Storage can return an old backup. The restore screen shows its date,
  which moves at most once a day while there is nothing to send. A store can also return
  new copies with old entries, and then the date is wrong.

### What a recovery key cannot do

- **An old key opens what was sealed before it was replaced**, for whoever kept a copy of
  the store. Old entries are not sealed again.
- A device goes on sealing to the old key until its next sync tells it otherwise. A store
  can hide the notice from it.
- A device without shared keys cannot follow a replacement by itself. It stops, reports
  `ReplacedElsewhere`, and needs the new key typed in. Until then its new messages are
  in no backup. Its "delete for me" also reaches only itself and the backup.
- Replacing a key deletes the copies of every device. A device without shared keys that was
  lost before then had the only other copy of its history key, so what only it had received
  is gone. Restoring with the old key on a device that is left, before the replacement,
  saves it.
- Without shared keys, "delete all history" travels in the deleting device's copy. It does
  not reach a device that is outside the backup. If the recovery key closes before the
  deletion was synced, other devices keep their messages, and what the deleting device
  never held stays in the backup: carrying it out later, at a restore, could
  empty the backup that the user just asked for.
- Where devices share their keys, one that has not heard of a replacement can rotate the
  history key and seal the result to the old recovery key. If its clock is ahead, the others
  write with that key until it hears.
- Two devices without shared keys that each *make* a recovery key have two backups. "Delete
  all history" on one empties the store. The other device sends its backup again, but if it
  is lost, its backup is gone. Neither can restore the other's backup until it turns its
  own off, because a deletion it carries would reach the restored one too.
- Messages that a device deleted stay deleted, also in a backup it restores later. If its
  clock was ahead when it deleted everything, that takes in what others got in that gap.
- Without shared keys each device has its own history key. When a device leaves, each of the
  others must make a new one.
- A device that was removed knows the MAC key. With write access to the store it can
  plant history keys and messages, a "delete all history", or a notice that the key was
  closed. It reads nothing that is
  sealed after the rotation.
- Messages that a device got by approval are not in its backup.
- The notice of a closed key stays in the store. It holds an id and a date.

[`formal/recovery_backup.pv`](https://github.com/isaiah-harville/Pigeon/blob/main/formal/README.md)
proves the claims above and finds the attacks by a device that has not heard and by a removed device.

## Losing every device

The user signs in on a new device and the host lists it. Contacts and groups let
it in through the signed list, and a group owner keeps their role. Old messages
come back from iCloud or a recovery key. With neither, they are gone. Restoring
never restores an identity or MLS state, because reusing MLS state can reuse
keys.
