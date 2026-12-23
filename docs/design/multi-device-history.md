# Old messages on a new device

Issue #263, unit D1. This page is part of the
[multi-device design](multi-device.md), which defines its words and lists the
systems it follows. The decision is
[ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md).
D4 is built: the entries, the merge, deletion, the copy on this device, and the
exchange with a store, in `crates/pigeon-client/src/history/`. So is D5, the iCloud
route, in `sdks/swift/Sources/PigeonCloudHistory/`. It has not run against real
iCloud. The other two routes are not built. The guides for a host are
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
  earlier. It cannot change its text.
- **An edit or a deletion is checked twice** against the original's sender: when it
  is recorded, and again when it is imported. In a chat with an account, any device
  of the sender's person may make it. It is written down as a change by the device
  that sent the original, so an import checks for that one device. The time limits of ADR 0014 apply
  when it is recorded.
- **A change can arrive before its message**, as on a new phone whose history is
  still on its way. It waits, and applies only to a message from the same sender.
  Its time limit cannot be checked then. A change that another of the author's
  devices made is lost if it comes first, because nothing yet says who sent the
  original.
- **Imported messages keep a mark** that says whether they came from the store or
  from a named device.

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

`resend` records nothing. History already has the message if it keeps it, and one
from an ephemeral chat stays out.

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
| Delete all history | The store is emptied and every history key is replaced. Only `Removed` entries and one `HistoryDeleted` entry are left, under the new key. |

**A clear names the messages it removes, not a time.** Someone can write a message
before the user clears the chat and have it arrive after, because their phone had
no signal. A clear up to a time would drop that message unseen. The cost is 16
bytes for each message removed.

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

A device keeps a set of members it trusts with history. It starts with itself.
The user adds one by tapping Approve. A device also accepts an approval that
comes from a member already in its set. A ghost is in nobody's set, so its
approvals count for nothing.

1. The new device N opens chats with its own devices, as any listed device does.
2. N sends each one its name, its model, and a commitment:
   `SHA-256("pigeon.device-approval.commit.v1", N, E, nonceN)`, where N and E are
   the two member ids.
3. The older device E answers with `nonceE`. N reveals `nonceN`, and E checks the
   commitment.
4. Both compute the code with HKDF-SHA-384 over both nonces, both member ids, and
   the person id. It is shown as three four-digit numbers.
5. The user compares the screens and taps **Approve** on E.
6. E stores the approval with N's member id, then tells N and the devices in its
   set.
7. Any device in the set seals entries under a fresh key, uploads them as
   attachments to N's mailbox, newest first, and sends the pointers in its chat
   with N.

**The directory cannot swap the key.** The prompt, the code, the approval, and
the encryption all use the member id that MLS authenticated. A different key is a
different device with its own prompt. The commitment stops an attacker from
trying keys until the code matches. A six-digit code made from the key alone was
matched in 187,511 tries, in under four minutes on one core. With the
commitment, one try succeeds about once in 2^39.

The prompt shows:

> **Send old messages to "Sam's iPad"?**
> iPad, added today at 14:02.
> Approve only if this code is on its screen: **4821 7730 1956**
> [Approve] [Not now] [Not mine]

The name and model are what the new device claims. The screen says so.

| Case | Result |
| --- | --- |
| Not now | Nothing is sent. The device stays in settings, where the user can approve it later. |
| Not mine | [Rejects the device](multi-device.md#not-mine). Old messages are never offered to that key. |
| Ignored | The prompt stays. It never turns into an approval. |
| Every other device is offline | N shows "Open the app on another device to get old messages". The prompt is worked out from the list, so it appears when E next opens. |
| N is offline | E shows the prompt without a code or an Approve button until N answers. |
| N was removed before the tap | E gets a fresh list first. If N is not on it, the prompt closes. |
| N is removed during the transfer | E stops before the next bundle. N keeps what it has. |
| N is removed and later listed again | It needs a new approval. |
| No other device exists | No old messages by this route |

One gap remains. A ghost can pretend to N that it is an older device and send N
false old messages. It learns nothing, and the user sees codes that differ, but N
has no button to refuse. Imported messages carry the mark described above.

## Recovery key

- **Format.** 32 random bytes and 3 check bytes, as 56 Crockford base32
  characters in groups of four. The check bytes are the start of a SHA-256 over a
  domain string and the key. That is 256 bits, which leaves 128 against a quantum
  search. The SDK makes it. A user cannot choose one.
- **Use.** The key is the seed of an ML-KEM-768 key pair, by the HPKE
  `DeriveKeyPair` that invite mailboxes use. Devices keep the public half and
  forget the key after showing it once.
- **Backup.** Entries sealed under a history key. Each history key is sealed to
  the recovery public key with HPKE, info `"pigeon.history-key.v1"`. A MAC key
  from the same seed covers the header, so the storage cannot swap in a backup.
  Devices keep that MAC key.
- **Rotation.** When a device leaves, the others make a new history key and seal
  it to the same public key. The user keeps the same recovery key.
- **Rollback.** Storage can return an old backup. The restore screen shows its
  date.

## Losing every device

The user signs in on a new device and the host lists it. Contacts and groups let
it in through the signed list, and a group owner keeps their role. Old messages
come back from iCloud or a recovery key. With neither, they are gone. Restoring
never restores an identity or MLS state, because reusing MLS state can reuse
keys.
