# Several devices per person

Issue #263, unit D1. Decision record:
[ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md).
D2 is built: signed lists, persons, and the header. So is D3: 1:1 messages reach
every device. So is D4: sealed history entries. So are D6 and D7: groups of persons. So is D5: the Swift package keeps
them in the user's iCloud, which has not run on real devices yet. So is D8: device
lists in Swift and Python. So are D9, D10, and D11. The design is for any app that embeds the SDK.

**What works today.** A host in Rust, Swift, or Python gives the client its directory's signed lists. A
1:1 message then goes to every device of the person and to the user's own other
devices. So do edits, deletes, reactions, and read receipts. A group made while everyone's
app uses one directory holds every device of each person (D6, D7).
[Give each account several devices](../pigeon-client/directory.md) is the guide. Users of an app
without accounts can [link their devices](../pigeon-client/linked-devices.md) themselves
(D11). The Pigeon app does not use any of this yet.

## Words

| Word | Meaning |
| --- | --- |
| Device | One SDK client: one root key, member id, mailbox, and MLS leaf per chat |
| Person | A set of 1 to 8 devices |
| Device list | A signed statement of an account's devices |
| Directory | The host server that signs device lists |
| Own device | Another device of the same person |
| History entry | One sealed fact, such as a message, an edit, or a deletion |

## What each choice follows

Each source was read for this design. "Differs" says where Pigeon departs.

| Choice | Follows | Differs, and why |
| --- | --- | --- |
| Each device has its own key and leaf | [Sesame](https://signal.org/docs/specifications/sesame/) supports per-device identity keys. [RFC 9750 §3.7](https://www.rfc-editor.org/rfc/rfc9750.html) allows several clients for one user, each with its own keys. | No difference. Signal ships per-user keys. |
| Server lists the devices | Sesame's server holds the record of users and devices. [iMessage](https://support.apple.com/guide/security/how-imessage-sends-and-receives-messages-sec70e68c949/web) gets every device's key from Apple's directory. | The list is signed, so group members can each check it. |
| Signed, versioned list | [WhatsApp](https://www.whatsapp.com/security/WhatsApp-Security-Whitepaper.pdf) (version 10, 30 October 2026) signs a device list and stamps it with a time. | WhatsApp's primary phone signs. Here the host's server signs, because no device is primary and the user takes no step. [Wire](https://wire.com/hubfs/Whitepapers/-wire-security-whitepaper.pdf) also trusts an organization's authority, which issues X.509 credentials to clients. |
| Peers compare lists inside messages | WhatsApp's "In Chat Device Consistency" puts both list times in every message. | Pigeon sends the version and a digest, so two lists with one version are caught. |
| 1:1 fan-out over pairwise chats | Sesame, WhatsApp "client-fanout", and iMessage encrypt once per device. | The pairwise session is a two-member MLS group instead of Double Ratchet (ADR 0004). |
| One leaf per device in groups | RFC 9750, Wire, and [XMTP](https://docs.xmtp.org/llms-full.txt) | No difference. |
| Any member may ask for a listed device change, and an admin's device commits it | RFC 9750 §6.4 leaves membership rules to the application. [RFC 9420 §12.1.8](https://www.rfc-editor.org/rfc/rfc9420.html#section-12.1.8) lets a signer the group already trusts propose adds and removes. | The directory signs one list instead of one proposal per group and epoch, so it never learns which groups exist. |
| Trust falls when an unverified device appears | Wire "degrades" a verified conversation when a participant adds a client that is not verified. | No difference. |
| Notices | [RFC 9750 §8.4.3.1](https://www.rfc-editor.org/rfc/rfc9750.html) says to show membership changes. Wire tells existing clients about a new one. [Apple](https://support.apple.com/118247) warns in the conversation. | No difference. |
| Sealed iCloud history | [Messages in iCloud](https://support.apple.com/102651) keeps messages in iCloud under a key on the user's trusted devices. | The SDK seals entries itself, because CloudKit's keys are not exclusive to the user by default. It never copies the key into iCloud Backup, which Messages does by default. |
| Approval before old messages | Signal [asks on the phone](https://signal.org/blog/a-synchronized-start-for-linked-devices/) before it sends history. Matrix shares keys only with verified devices of the same user. | Signal scans a QR code. Here the device joins chats first and asks later. |
| The approval code | [Matrix SAS](https://spec.matrix.org/latest/client-server-api/#short-authentication-string-sas-verification): commit, reveal, compare three four-digit numbers. | Matrix commits to an ephemeral key. MLS already authenticates the two devices, so Pigeon commits to a nonce. Only the older device has a button. |
| Recovery key | [Signal](https://signal.org/blog/introducing-secure-backups/) shows a 64-character key. WhatsApp offers a [64-digit key](https://engineering.fb.com/2021/09/10/security/whatsapp-e2ee-backups/). | The user types it back before it is used, as in Signal. Pigeon adds check characters, as [Labyrinth](https://engineering.fb.com/wp-content/uploads/2023/12/theLabyrintHencryptedMessagestorageProtocol_12-6-2023.pdf) does. |
| New backup key when a device leaves | Labyrinth specifies a new epoch when a device is revoked. | Pigeon wraps each key to the recovery key's ML-KEM key. [Matrix](https://spec.matrix.org/latest/client-server-api/#server-side-key-backups) also encrypts backups to a public key. |
| A MAC over the sealed keys, from the recovery key | Matrix proposes it in [MSC4048](https://github.com/matrix-org/matrix-spec-proposals/pull/4048), which is still open. | Matrix's current backups carry a MAC that covers nothing, so anyone with the public key can add to one. |

Eight choices have no shipped precedent that we found:

- The server, not a device, signs the whole list.
- One signed list authorizes commits in every group.
- An earlier device can reject a later one.
- A member who cannot check a commit's list waits at that commit.
- A relay's permanent controller is an ML-DSA-65 public key that nobody holds. The
  idea is common for elliptic curves. We found no use of it with ML-DSA.
- A device joins chats without approval but needs approval for old messages.
  iMessage does the first half and Signal the second. We found no system that
  does both this way.
- A restored device makes a new history key before it writes. Labyrinth describes the
  risk of a planted key and accepts it.
- A notice in the store tells a person's other devices that a recovery key was
  replaced or turned off. Other systems ask their account server.

Key transparency ([draft-ietf-keytrans-protocol-06](https://datatracker.ietf.org/doc/draft-ietf-keytrans-protocol/))
would let users audit a directory. Apple runs it for iMessage. It is still a
draft and needs a log service, so it is not part of this design.

### Would any system send old messages on the directory's word alone?

We found none that is end-to-end encrypted.

| System | What a new device needs for old messages |
| --- | --- |
| Signal | The user scans a QR code on the phone and chooses to send history |
| WhatsApp | The primary phone links the device and signs its key |
| Messages in iCloud | Membership in the user's iCloud Keychain |
| Messenger (Labyrinth) | A recovery code, held by the user, behind a PIN, or in a cloud drive |
| Matrix | A verified session or the backup key |
| Wire | A backup file and its password |
| XMTP | A wallet signature. Sync is on by default. [XIP-64](https://improve.xmtp.org/t/xip-64-message-transfer/917), a draft, says that default "created an attack vector" and asks for an action on the existing device. |

## Device model: the two shapes compared

| | One root key, many leaves | One key per device, grouped into a person (chosen) |
| --- | --- | --- |
| New device setup | Needs the root private key from an old device or a server | Makes its own key |
| `AGENTS.md`: identity keys never leave the device | Broken | Kept |
| Relay mailbox | Shared, since the address is a hash of the root key. One device's `ack` deletes the other's mail. | One per device, as today |
| A person's own messages | OpenMLS does not return a member's own messages, so a shared leaf would hide them from the other devices | Each device has its own leaf, so it decrypts them |
| Leaf binding (extension `0xf002`) | Needs the root key at each new KeyPackage | Unchanged |
| One leaf, capability key, recovery key, receipt, and 1:1 chat per member id | Rewritten in `pigeon-core` and the relay | Kept |
| Lost device | Root key is exposed, so the person needs a new identity | Remove one device |

| | One MLS group per 1:1 chat | Fan-out over device pairs (chosen) |
| --- | --- | --- |
| Commits | Every device change. Needs an ordering service. | None |
| Two devices change the set at once | One commit loses and retries | Nothing to order |
| Relay | Sees a lasting group with one capability per device | Sees sealed messages to mailboxes |
| ADR 0016 seal key | Changes with each epoch | Unchanged |
| Bytes to add a device | At least a 49 KB commit and a 46 KB Welcome (measured for 2 members) | A 16 KB KeyPackage and a 28 KB Welcome per peer device (ADR 0004) |
| Bytes per message | One copy, about 5.5 KB | About 3.5 KB for each other device |

## Data shapes

The schema is `crates/pigeon-core/proto/pigeon/wire/v1/person.proto`, and
`proto/directory/device-list-v1/` holds golden lists for a server to test against.

```proto
// Signed bytes are "pigeon.device-list.v1" || body, with an empty ML-DSA context.
message SignedDeviceList {
  bytes body = 1;       // an encoded DeviceList, verified before it is decoded
  bytes signature = 2;  // ML-DSA-65, 3,309 bytes
}
message AccountName {
  string directory = 1; // at most 64 bytes, never changes
  string account = 2;   // at most 256 bytes
}
message DeviceList {
  AccountName account = 1;
  uint64 version = 2;            // from 1, only rises
  int64 issued_at_ms = 3;
  repeated ListedDevice devices = 4;  // 0 to 8, sorted by member id
}
message ListedDevice {
  bytes contact_card = 1;   // version 4 card: member id, mailbox, relays
  uint64 added_version = 2; // the list version that first held it
}
// A new field of PairwisePayload, inside MLS.
message PersonHeader {
  AccountName sender = 1;
  AccountName recipient = 2;
  ListStamp sender_list = 3;     // version and SHA-256 of the body
  ListStamp recipient_list = 4;
  string conversation_id = 5;    // set only on a copy to an own device
}
```

```rust
enum PersonId {
    /// SHA-256("pigeon.person.v1", length of directory name, directory name, account).
    Account([u8; 32]),
    /// A contact with no directory: one device.
    Device(MemberId),
}
/// Oldest first. The one place that decides who receives. 1:1 chats and groups
/// both call it.
fn Person::effective_devices(&self) -> Vec<MemberId>;
/// Whether what `device` sends counts as this person's.
fn Person::speaks_through(&self, device: &MemberId) -> bool;
```

A person holds the newest verified list, the list version in which this client
first saw each device, and who rejected each device.

**No signing key is part of a list or of a person id.** A directory has a name
that never changes. When it moves to its next key, it signs the same body again.
The version, the digest, and every person id stay the same, so a peer that pins
the old key and one that pins the new key agree. The first version of this
design put a hash of the key in both. A key change would then have renamed every
person, and two peers would have seen a conflict. An `AccountBinding` from ADR
0008 also has the directory's name and no key, so its person id is known before
the first list.

**Two questions have two answers.**

- *Who receives?* `effective_devices` is the listed devices, minus each one that
  an older effective device rejected. It uses only facts that group members can
  share. Each member hears from different devices, so "has this device named the
  account?" cannot be part of it.
- *Who speaks for the person?* A device joins the person only if the list names
  it **and** it names that account in its own `PersonHeader`. `speaks_through`
  answers this. Otherwise someone could list another person's device under their
  own account and have its messages count as theirs.

A device refuses a payload whose recipient is an account other than its own. So
if someone lists Bob's phone under their account, the phone shows nothing that is
sent to them. A device that was never told its account shows every payload, as
released clients do.

**A device learns its account from its own host, never from a list.** The host
calls `Client::set_account`. A device that took the account of any list with its
card on it would confirm exactly the lie that the rule above catches. The
account is set once. Another account needs another identity.

## Adding and removing devices

**The directory.** A device signs in to the host and uploads its card. The host
adds it, raises the version, signs, and publishes. Go 1.27 signs with the
standard library's `crypto/mldsa`, which the prototype checked against
`pigeon-core`. The signing key belongs in a secret store. An app can pin two
keys, so a host can move from one to the next.

The server encodes each version once and stores the bytes. Two encodings of one
version have two digests and look like a conflict. A version that is too high
cannot be taken back under the same key, so whoever steals the signing key can
also stop later lists. A host that recovers from a theft pins a new key and
unpins the stolen one. A client then takes the next list under the new key,
whatever its version. Versions start over, and the devices it knew stay older
than every other one. This follows
[TUF §5.3.11](https://theupdateframework.github.io/specification/latest/), where
a client that rotates keys deletes the metadata the old keys signed. While both
keys are pinned, versions only rise.

**Every client** runs the same steps when it gets a list. It gets one from the
host, inside a chat from the person's device, or in a group commit.

1. Check the signature against the pinned keys, then the directory's name and
   the format. Refuse an older version. The list already held changes nothing.
2. Store the list.
3. Compare `effective_devices` with the chats and leaves held. Open what is
   missing and drop what is extra.
4. Record one notice per change.

Step 3 reads state, not history, so running it twice or after a crash gives the
same result. Two devices that run it at once in a 1:1 chat share nothing. ADR
0004 already settles crossing KeyPackages.

| Case | Result |
| --- | --- |
| A KeyPackage arrives before the list | The core holds the sender's payloads until they are a contact. The first payload holds the sender's signed list, and the core reads it before it decides to hold. A pinned key must have signed it, and the header must name the same account. |
| A client is offline during a change | It applies the newest list when it returns. Lists are whole, so it can skip versions. |
| A peer quotes a newer list | The client asks the host for it with `DeviceListWanted`, and uses the copy in the chat if there is one. |
| Two lists share a version but not a digest | The client keeps the first and refuses the second with `DirectoryError::Conflict`. The host gets `DirectoryConflict`, also when a peer quotes such a list. |
| The list is empty, or shares no device with the old one | The chat stays. The notice says every device was replaced. |
| A listed device sends nothing | Its mailbox entries expire on the relay after 30 days. A host should drop devices it has not seen for 60 days. |

`lists_to_refresh` names the lists that are older than 24 hours, and a host
fetches those before it sends. If its server cannot be reached, it sends anyway,
and the message goes to the devices on the list held. A send with an old list also
raises `DeviceListWanted`, once a day for each account.

**A device's relays are the ones on its card in the list.** When a user changes
relays, the host uploads the device's new card and publishes the list again.

### When a device takes nothing

A relay keeps an entry for 30 days, so a device that is switched off costs the
sender nothing while its relay works. Messages wait at the sender only when a
device's relay is unreachable or full, or when a listed device has never come
online and has no chat yet. The rule is that one such device never stops messages
to the person's other devices, and that no message goes missing in silence.

- The sender stores the content once. Each device's queue holds a name of about
  80 bytes for it. The content goes when the last queue that names it has sent it.
- At most 32 encrypted copies, or 1 MiB, wait for one device's relay. The rest of
  its queue is not encrypted yet, so a dead relay does not use up the budget that
  all chats share.
- All these copies together take at most half of that budget. A device with none on
  its way may have one item past that, up to three quarters. So a device that
  answers still gets its messages, one at a time, when many others do not.
- A device that has not answered its KeyPackage for a week is sent it again when the
  host gives the client the person's list. So is one whose card names another relay.
- A device's queue holds 2,048 messages or 4 MiB. All queues hold 16 MiB of
  content together. That is 68 messages a day for the relay's 30 days.
- When a queue is full, the device's oldest messages make room. The sender's host
  gets `DeviceMissedMessages`, once. The device is told how many are missing before
  anything else reaches it, and its host gets `MessagesMissed`, so the chat can
  show the gap. History can fill it on the user's own devices.
- When every device of the person would lose something, nothing is sent and the
  sender gets an error, as with one contact today. The user's own devices never
  stop a send.

| System | A device that is away for long |
| --- | --- |
| [Signal](https://support.signal.org/hc/articles/360007320551) | Unlinks a linked device after 45 days. Its [server](https://github.com/signalapp/Signal-Server/blob/6bfe101c7d9548995cde436e4c689a349d477f7b/service/src/main/java/org/whispersystems/textsecuregcm/storage/foundationdb/FoundationDbMessageStore.java) drops the oldest messages of a queue that is too large. |
| WhatsApp | Keeps an undelivered message [up to 30 days](https://www.whatsapp.com/legal/privacy-policy) and [logs out](https://faq.whatsapp.com/378279804439436) a linked device after 30 days of no use. |
| [Matrix](https://spec.matrix.org/latest/client-server-api/) | Marks a gap in a room with `limited`, and tells a device which keys it was not given with `m.room_key.withheld`. |

Dropping the oldest follows Signal, and telling the device follows Matrix. We
found no system that tells the device how many messages it missed.

**Every device can fetch an attachment.** The relay allows each 1:1 attachment
three fetches for each of 15 devices, the most that two people can list without
the one that uploads. It does not learn how many devices there are
([design](attachments.md#relay-blob-protocol-1-on-blobws)). A relay older than
0.10.1 deletes the attachment after three fetches in all. Past three devices, some
then get the message and thumbnail but not the file.

It is stored once, on a relay of one of the person's devices. Their other devices
may read other relays, so each also fetches from the relays of the devices on its own
account's list. That shows the relay the network address of each device that fetches.

An attachment sent before a device was added is not promised to that device,
which gets new messages only. It can come with the user's
[sealed history](multi-device-history.md), if the app keeps one.

### What a removed device can still read

- Everything it received before.
- 1:1 messages from a peer that has not yet applied the new list.
- Group messages until the removing commit lands. After that, only the later
  commits' count, size, and time, for the bounded period in ADR 0009.
- **Sealed iCloud history, if it is still signed in to the same Apple
  Account.** See [what removal cannot do](multi-device-history.md#what-removal-cannot-do).

It cannot rejoin with an old list, because each client keeps the highest
version it has seen. A KeyPackage from it opens only a message request.

### "Not mine"

The user taps **Not mine** on a device notice or an approval prompt. That
device sends `RejectDevice { member_id }` to its own devices and to its 1:1
peers, and commits it in the person's groups.

- A rejection counts only from a device that joined the person before the
  rejected one, as the receiver saw it. A ghost is newer than the real devices,
  so it cannot reject them. Two devices of the same age cannot reject each other.
- A rejection counts only while its sender is on the list. A stolen old phone
  could otherwise block the user's new one for good. If the sender comes back, the
  rejection counts again. A directory therefore cannot remove one by dropping
  its sender for one version, and a client that skipped that version agrees.
- A device that an older one rejected cannot reject others.
- A receiver that meets the person for the first time has only the directory's
  `added_version` to go by. The member that the host vouched for before there was
  a list is older than every listed device.
- A new device whose `added_version` is not above the list already held was
  missing from that list. It counts as the newest, whatever the directory says.
- A device that leaves and returns is as old as it was. A client remembers 32
  devices of a person and forgets the newest ones that left first.

The directory can answer by listing a new key, which starts a new notice, or by
dropping the real devices, which a chat that knew them shows. The app should also offer
the host's own "sign out everywhere".

## Groups

Policy version 5 replaces the flat member list in the group context. The schema is `crates/pigeon-core/proto/pigeon/wire/v1/group_persons.proto`. Each
person has an id, the leaves they have, and, with an account, what the group last
learned from its list: the version, digest, and signer, the listed devices, and in
which order it saw them. Every member works that out from the lists that commits
carry, so all of them hold the same.

- `owner_person_id` and `admin_person_ids` replace the member ids. Every device
  of an admin is an admin. Recovery endorsements count persons, not devices.
- **An admin's device commits every change.** `SyncDevices { person_id, list }`
  and `RejectDevice { member_id }` come from any member, as a request inside the
  group. The commit carries the signed list, or the older device's signed
  rejection. Every member checks it, so an admin cannot add or drop a device on
  their own word. One commit can add and remove.
- **A person never has a leaf beyond `effective_devices`, and may lack one for a
  while.** A device can be added only after it has answered with a KeyPackage. A
  removal does not wait for that. `missing_member_ids` in the group's state names
  each device that is not in yet, and the next sync goes on with it.
- Any device of a person may leave for the whole person. An admin removes a
  person, never one device. A person stays while they have no leaf at all, for
  example between losing a phone and getting the next one.
- Each leaf names its account, signed by the device. A list alone cannot put
  someone's device into a group as another person's.

**Where this differs from the first design, and why.**

| First design | Built | Why |
| --- | --- | --- |
| Any member commits `SyncDevices` | Members ask, and an admin's device commits | The relay takes a new capability set only from an admin. A commit it does not follow with one leaves the removed device able to read, and the added one unable to. |
| New leaves equal `effective_devices` | Never more, sometimes fewer | One device that is switched off would hold up the removal of a stolen one. |
| Member keys are signed for the owner's person id | For the root key that founded the group, which never changes | Join material exists before the group has persons, and the constant key stays valid when the owner replaces that device. |
| A rejection is an MLS proposal | A signed statement in the commit | An older device's proposal is lost when another commit moves the epoch first. The statement stays valid until it is used. |

**Who commits.** An admin's device that has something to do commits it. While no
admin device is in the group, any member's does. If two
collide, the relay's coordinator orders one. The other sees that the leaves
already match and stops. A device that the list no longer names never commits its
own removal: it leaves that to another. Each device asks another device at most once
a day, and asks the admins about one person at most once a day. A repeated request
changes nothing and sends nothing.

**Which device gets the Welcome's notice, from whom.** The new device answers the
member who asked it. The admin sends the notice to that member in the group, and
they pass it on in their chat with the device. The admin needs no chat with it. The
person's other devices in the group pass it on too, so a member who asks and then
goes silent cannot keep the device out. If the asker was the only one who could reach
the device, it has a leaf and no Welcome. The directory then drops and lists it again.

**The relay's permanent controller is nobody's key.** The relay lets no commit
remove a group's first controller. In a version 4 group that is the owner's
device. In a version 5 group it is a public key computed from the group's
coordination id with MGF1 ([RFC 8017](https://www.rfc-editor.org/rfc/rfc8017.html#appendix-B.2.1)),
like the internal key that nobody can spend in
[BIP 341](https://github.com/bitcoin/bips/blob/master/bip-0341.mediawiki). No private key
is made, so none is stored, logged, or wiped. An admin's device does everything a group
needs from a controller:

| Relay action | Who may | In a version 5 group |
| --- | --- | --- |
| Register the group | Any controller in the set it signs | The admin who made it |
| Replace the capability set | Any controller | An admin's device, after each commit |
| Register again after the relay forgot the group | Any controller | An admin's device |
| Revoke the group | The permanent controller only | Not used. Dissolving replaces the set, every client refuses to send, and the relay deletes the group after 30 days without use. |
| Recovery | A new coordination id, so a new registration | An admin's device |

**A commit whose list this client cannot check.** If a list is signed by a
directory key that the host has not pinned, the client cannot tell whether an admin
made it up. It holds the group at that commit.

- The host gets `GroupCommitHeld`, once, with the account and the key's id. The
  group's state shows `held_commit` until it ends.
- Nothing is sent to a held group, and later commits wait. The user's other chats
  and groups go on.
- The hold is in the stored state, so a restart keeps it. It ends when the host pins
  the key and the entry is read again.
- **A host that knows no such key refuses the commit** (`RefuseGroupCommit`). The entry
  is then treated like any commit that breaks the rules: the client drops it with a
  security warning and goes on, and only the admin who made it is left behind. If the
  commit was good after all, this client is the one left behind until someone adds
  it again.
- The relay keeps a group's order of commits for 30 days, or 16 changes. After that
  the member must be added again.
- Holding keeps no removed device in the group. The relay stopped taking and giving
  it messages when the commit was ordered, and the members who hold send nothing
  under the old keys.
- An admin who is not the owner can cause a hold with a key they made up. The members
  can't tell that apart from a key their app does not know yet, but the host can.
- A list by a pinned key that is too old is refused at once. No pin would change that.
- While a directory changes its key, a host keeps both keys pinned until every
  admin's app has the next one. Otherwise its groups are held at the old key.

**Coming back.** A device that left a group may be added again with the rules of a
version 4 group, plus these. The group must have the same founder and owner, not be
dissolved, and be past the last epoch the device saw. Then one of these must hold:

- The adding device was an admin when this device last looked.
- This user asked to join by link.
- The adding device is on this device's own copy of the list of a person who was an
  admin then.
- One of the user's own devices, in the group as the same person, passed the notice
  on.

So a phone that was listed again gets back in, also when every admin device it knew
has been replaced, and an old Welcome opens nothing.

**Which groups are version 5.** A group is made as version 5 only if its creator
pinned a directory, every member's join material says that their app reads version 5
and uses the same directory, and the creator holds the list of each account
named. Otherwise it is version 4, as before.

- A version 4 group stays one for good. Nothing upgrades it, so no member is cut
  off. MLS lets a group require an extension only when every member supports it
  ([RFC 9420 §7.2](https://www.rfc-editor.org/rfc/rfc9420.html#section-7.2) and
  [§11.1](https://www.rfc-editor.org/rfc/rfc9420.html#section-11.1)), and the usual way
  to change that is a new group.
- An app that pins no directory, such as the Pigeon app, makes and joins version 4
  groups only. In one of them each device is a member of its own.
- A version 5 group cannot take someone whose app reads only version 4. The admin
  gets `GroupInviteeNotAdded` with the reason.

**What the client does (D7).**

- It looks at each person whose leaves differ from their list. The person's own
  devices act at once, because the new device always has a chat with them. Admins'
  devices follow 10 seconds apart, and other members' a minute apart, at most ten
  minutes. If no admin's device stays, members follow 10 seconds apart. A step that waits for an answer is tried again after 5 seconds, and
  then at twice the last wait, up to ten minutes. Anything that arrives brings it
  forward. On a test relay a new device was in the group after 50 to 115 seconds. Most of
  that is the delay on messages between a person's own devices.
- An event names the member's device, their person if the held list confirms it, and
  whether it was this user (`MemberRef`). Group receipts count a person once.
- A held group's connection stays closed (`GroupHeld`, `Group::held`). The client
  reads the entry again after `pin_directory`. `refuse_group_change` drops it.
- A file sent to a group may be fetched by each device there and by each listed
  device that is still missing. The client sends that count, and the relay takes up to 128.
- The client's history lets any device of a person change what another of theirs
  sent, as in 1:1 chats. It compares the persons at the time each message was recorded.

**Limits.** 127 leaves, counting devices, because the relay takes 128 capabilities
and one belongs to the permanent controller. That is 127 people with one device, 63
with two, or 42 with three. If a full group cannot take a new device, the client
raises `GroupDeviceNotAdded`, once for each device. The person keeps the group on
their other devices.

**Two limits of what the group remembers.**

- The devices added together with a person count as their oldest. If a newer device
  joined the group first, an older one that joined later cannot reject it there. The
  directory can drop it, and the person can leave with all devices.
- The group forgets a person who is removed, with their list version. An admin who
  adds them again can use an older list and bring back a device that a later one dropped.
  A member who has the later list does not show that person as confirmed, and the next
  sync removes the device.

**What a dishonest directory can do in a group.** It can add a ghost to the
owner, and the ghost can then use the owner's role. It cannot do that without a
notice in the group.

### When no admin has a device left

A group's creator is often its only admin and has one phone. When they replace it,
no admin's device is left to commit anything. Then any member may take the lost
devices out, in two commits.

1. **`DropLostAdmins`** removes every admin device and moves the group to a new
   mailbox on the same relay.
2. **`SyncDevices`** adds the admin's next device, as any other.

**Each member checks the first commit alone.** It carries the signed list of every
person who has an admin device in the group. Each list must be by a pinned key, with a
higher version than the one the group follows, and none may name any of those devices.
So one admin with a working phone is enough to refuse it, and two admins who both lost
everything can be replaced together. An old or repeated list does nothing, and neither
does the word of the relay. If the list is by a key that is not pinned, the group is
held as above. A member's own older copy of the list does not matter, because the
commit brings the newer one.

**Who is an admin then.** The role stays with the person. Their next device has it as
soon as it is in. If the list names no device, because the account was closed, nobody
becomes an admin. Messages, device changes, rejections, and leaving go on, and any
member commits them. Adding or removing people, renaming, roles, moving, and
dissolving wait for an admin. `Group::admins` is empty, so an app can say so and offer
a new group.

**Why the group moves.** The relay goes on trusting the lost device's key, and only
that key could take it off. The member registers the new mailbox first. The commit goes
to the old one only when the relay has confirmed that, and both steps are stored, so a
crash or a relay restart at any point ends in the group moved or not moved. The relay's
address and its coordinator's key can't change in this commit. While no admin device is in, each
member's key can replace the relay's set of keys, so no step depends on the member who
registered it. The commit that brings an admin's device back ends that.

**Races.** The old mailbox's coordinator orders everything up to the first commit.
If two members commit, one is ordered and the other's registration is unused and
expires. If the lost device commits first, that change stands, and the members try
again on top of it. After the first commit nobody reads the old order any more.

**What the lost device can do before the list drops it** is all that an admin can:
remove people, make admins, dissolve the group, or shut others out at the relay. Drop a
lost device from the list at once.

**Members who are leaving.** A leave needs someone else's commit. While no admin
device is in, everyone commits it, also those who are leaving themselves, or they would
wait for each other. They can also take the lost devices out.

**Members who were away.** The old mailbox stays readable for 30 days, and each member
fetches the messages in it that they have not read. What a member wrote before they
knew goes to the new mailbox, or is read from the old one. The lost device can still
close the old mailbox to the others. What a member had not read there is then lost, and
the client raises `GroupSecurityWarning` with code 5. A message that a removed device
sent to the old mailbox is not shown, with code 4. A member who has not read the change
yet still shows such a message, as after any removal. After 30 days the relay has dropped
the old mailbox. Someone who was away that long gets nothing until they are added again,
as in any group.

**Coming back without an admin.** A device that was in the group before accepts the
Welcome of a member who is no admin only if it sees for itself that every admin device
it knew there was taken off the list of its person: a newer list lacks the device, or
says it was added later than the list the group followed. The second case lets a lost
phone that was found come back. A directory must give a device that it lists again the
version that lists it again. The member who adds it must be one it knew there, or be on
its own copy of the list of a person it knew there. The relay gives a Welcome out only
three times, so a device that can't tell yet keeps it, asks the app for the lists, and
tries again when it has them. It does not take the word of someone who joined the group
while it was away.

**What stays possible.** While no admin device is in, a member with a modified
client can replace the relay's set of keys and shut the others out of the mailbox. They
can't read more, choose members, or become an admin. An admin's next device can't end
it, because nobody can add that device without the mailbox. Unless that member lets the
others back in, they need a new group.

The new device must have someone in the group as a contact, because it answers only
contacts. We found no shipped system in which members take over from lost admins by a directory's
word. The parts have precedents: the coordinator's order, MLS commits by any member
([RFC 9420 §12.4](https://www.rfc-editor.org/rfc/rfc9420.html#section-12.4)), and signed device lists.

## What reaches a person's other devices

One rule covers 1:1 chats. A payload goes to every device of the peer, and a
copy goes to every own device with `conversation_id` set. Groups need no copy,
because each leaf decrypts every message.

| Event | Peer's devices | Own devices |
| --- | --- | --- |
| Message, edit, delete, reaction | yes | yes |
| Read receipt | yes | yes, and it clears the unread mark |
| Delivery receipt | the peer's devices | no |
| Typing | yes, live only | no |
| Block, unblock, request accepted or declined | no | yes |
| Mark as verified | no | **no** |

- A client accepts an edit or delete when the sender and the original's sender
  are the same person. The client's own history checks this. A host that keeps its
  own passes the event's `conversation_id` to `change::check` as the changer, and
  the conversation the original is in as its sender.
- Copies to own devices are `QUIET` (ADR 0014). The relay stores them without a
  push, so sending from a phone does not alert the user's tablet.
- "Read by N" counts persons. The core reports a group read receipt for
  messages that any own device sent, and one from an own device for all it names.
- A block names a person and covers devices listed later.
- "Verified" does not sync. A ghost own device could otherwise mark anyone as
  verified.

**Suspended apps.** Each device has its own mailbox, push token, and spool, so
[ADR 0017](../adr/0017-sdk-hosts-receive-while-suspended-through-a-spool.md)
applies to each one unchanged. A push for one device's mailbox wakes that device.
Its extension signs with that device's root seed and writes to its own spool. The
relay deletes that device's copy only, and no device waits for another. A quiet
copy sends no push, so it is collected on the next push or launch, and within the
relay's 30 days. A device's list and approval messages take the same path, and
nothing is decrypted before launch.

**Safety numbers** stay per device pair. A person's page lists each device with
its own level and number. The person shows "verified in person" only when every
effective device is.

## Old messages

A new device gets old messages by one of three routes: sealed history in the
user's iCloud, a tap of approval on an older device, or a recovery key. The host
picks which to offer. With none, it gets new messages only.
[Old messages on a new device](multi-device-history.md) specifies all three, along
with deleting, rotation, and losing every device.

## What the relay learns

- It sees equal-sized entries reach the same mailboxes within seconds. That
  links one person's devices.
- Copies to the sender's own devices put the sender's mailboxes in the same
  burst as the recipient's. That can show who talks to whom, which ADR 0016 hid.
- It sees more traffic: `peer devices + own other devices` entries per message
  instead of one.

Clients deposit the own-device copies on a separate connection, after a random
delay of 2 to 30 seconds. That raises the relay's cost and is not proof. Hiding
it would need cover traffic or a mix network. Each copy gets its own delay, and
copies for one device stay in order. We found no system that does this. While copies wait, `pending_count` counts them, so a
host that waits for zero can wait half a minute longer. The group relay sees one more
capability per device.

## Public API

```rust
// pigeon-client
PinnedDirectory::new(name: &str, keys: Vec<SigningPublicKey>) -> Result<PinnedDirectory, DirectoryError>
Client::pin_directory(&mut self, directory: PinnedDirectory) // each time it opens
Client::set_account(&mut self, account: &str) -> Result<(), ClientError> // once
Client::account(&self) -> Result<Option<AccountName>, ClientError>
Client::apply_device_list(&mut self, list: &[u8]) -> Result<Person, ClientError>
Client::person(&self, id: &PersonId) -> Result<Option<Person>, ClientError>
Client::add_person(&mut self, id: &PersonId) -> Result<Person, ClientError>
Client::remove_person(&mut self, id: &PersonId) -> Result<(), ClientError>
Client::block_person(&mut self, id: &PersonId, name: &str) -> Result<(), ClientError>
Client::is_verified(&self, id: &PersonId) -> Result<bool, ClientError>
Client::lists_to_refresh(&self, to: &impl Recipient) -> Result<Vec<AccountName>, ClientError>
Client::reject_device(&mut self, device: &MemberId) -> Result<(), ClientError>
// A `Recipient` is a `Contact` or a `PersonId`. Every 1:1 send takes one.
Client::send_text(&mut self, to: &impl Recipient, text: &str) -> Result<String, ClientError>
Client::refuse_group_change(&mut self, group: &GroupId, signer: &str) -> Result<(), ClientError>
Group { persons: Vec<GroupPerson>, held: Option<HeldChange>, .. }
```

Swift and Python have the same calls on `MessagingClient`, with
these differences. A `PersonId` is text, and every 1:1 call that sends takes one in `member_id`.
`is_verified` and the list held are fields of `Person`. Text ids and keys come from
`DirectoryAccount.person_id()` and `directory_key_id(key)`. A list that no pinned key
signed throws `Untrusted`, and an older one throws `Outdated`.

D4 added these. [Keep message history](../pigeon-client/history.md) shows how a
host uses them.

```rust
Client::use_history(&mut self, option: HistoryOption) -> Result<(), ClientError>
Client::history(&self) -> Option<&History> // messages, search, contacts
Client::history_mut(&mut self) -> Option<&mut History> // delete, clear, delete_all
// These take the client only for short steps, so messages pass in between.
client::sync_history(client: &mut impl LendClient) -> Result<HistorySync, _>
client::rotate_history_key(client: &mut impl LendClient) -> Result<HistoryKeyId, _>
client::restart_history_store(client: &mut impl LendClient) -> Result<(), _>

// D9, on the new device and then on the older one
Client::ask_for_old_messages(&mut self, name: &str, model: &str) -> Result<(), ClientError>
Client::history_codes(&self) -> Result<Vec<HistoryCode>, ClientError>
Client::pending_approvals(&self) -> Result<Vec<DeviceApproval>, ClientError> // name, model, code
Client::approve_history(&mut self, device: &MemberId, code: &str) -> Result<(), ClientError>
Client::decline_history(&mut self, device: &MemberId) -> Result<(), ClientError>
Client::history_transfers(&self) -> Result<Vec<HistoryTransfer>, ClientError>

trait HistoryKeys { all, add, remove }
trait HistoryStore { owner, restore, put, remove, changes, put_media, media, remove_media, clear }
```

```swift
// PigeonClientSDK
let client = try MessagingClient.open(config: config)
try client.pinDirectory(directory: PinnedDirectory(name: "Example", keys: [pinned]))
try client.useHistory(keys: keys, store: store) // built

let person = try client.applyDeviceList(signedList: signedBytes)
let messages = try client.historyMessages(conversation: conversation, before: nil) // built
```

In Rust, `HistoryOption` is `None`, `Local`, or `Store { keys, store }`. In Swift,
`useHistory(option:)` takes `.off` or `.thisDevice`, and `useHistory(keys:store:)`
takes a store. The default keeps nothing, so no host syncs by accident.

New events come as one, `EventBody::Person`, with a `PersonEvent` inside:
`ConversationRenamed`, `DevicesChanged`, `DirectoryConflict`, `DeviceListWanted`,
`DeviceMissedMessages`, `MessagesMissed`, `OwnDevice`, `GroupDeviceChanged`,
`GroupHeld`, and `GroupDeviceNotAdded`. `DevicesChanged` lists
the devices added, removed, and rejected, and says when all were replaced or this
device was removed. D9 added `HistoryApprovalWanted`, `HistoryApprovalClosed`,
`HistoryCodeReady`, and `HistoryTransferred`.
What a sync imported, and that the store is full, are in the result of
`sync_history` instead of an event. With SDK history on, the client records each message before it hands the event over, so a host stores no
messages. Delivery and read marks still reach it only as events.

## Hosts without accounts

The Pigeon app has no directory. It can turn on sealed iCloud history once it
runs on the SDK. A replacement phone then gets old messages back. It still
needs a way to say that two devices are one person.

The person's devices say it themselves. An existing device scans the new one's QR code,
and each signs for the other with its own root key. No key belongs to the person, so none
has to move. [Link devices without a directory](linked-devices.md) is that design (D11).

## Compatibility

- **App 2.5.0 and SDK 0.9.0, and older.** They ignore the new payload fields. They see each
  device as its own contact and their edits work only from the sending device.
- **Groups.** A KeyPackage says that a client can read version 5, as an MLS
  extension it supports. A group starts at version 5 only if every member can. Version
  4 groups stay as they are: an admin adds each device as a plain member, and the
  owner's device cannot be removed. The Pigeon app and SDK 0.22.0 and older cannot join a
  version 5 group.
- **Stored state.** New checkpoint fields are additions. An `AccountBinding`
  reads as a person with one device, and nothing is rewritten. When such a
  contact proves its account, the conversation id changes from the member id to the
  person id, and `ConversationRenamed` tells the host once.
- **`add_vouched_contact`** stays for hosts with one device per account.

## Prototype

The prototype ran three to four real clients against a real relay behind the
post-quantum TLS proxy, on unmodified `pigeon-core` and `pigeon-client` at
`b980712f`. A Go program signed the lists. The output is in the pull request.

| Question | Result |
| --- | --- |
| Can a third device join a live 1:1 chat? | Yes. Each message reached all devices once, under one id. |
| Does Go's signature verify in `pigeon-core`? | Yes. A changed list and an older version were refused. |
| Does a removed device get anything? | Nothing in 3 s after removal, and its own message was refused. |
| Can a group hold two leaves of one person? | Yes. The second device saw the first one's messages. |
| Does history arrive without duplicates? | Yes. 1.7 MB and 20,005 records arrived, and 3 already held were skipped. |
| Does an approval stay with one device? | Yes. A ghost listed beside the real tablet showed a different code and got no old message. The prototype used six digits. |
| Do three writers agree? | Yes, in 300 random schedules. No deleted message came back. |

It also found two problems.

**State cost.** Each client command rewrote and sealed the whole checkpoint. The
prototype took 234 ms for one send with 200 chats. D3 stores each chat apart. The
times below are medians of 21 on an M5 Pro in a release build, before and after,
measured the same day with other jobs on the machine.
`scripts/measure-send-time.sh` repeats them.

| Device chats | Checkpoint | One send | One receive |
| --- | --- | --- | --- |
| 50 | 1.7 MB | 32 ms, now 13 ms | 32 ms, now 13 ms |
| 100 | 3.4 MB | 63 ms, now 18 ms | 64 ms, now 18 ms |
| 200 | 6.8 MB | 111 ms, now 15 ms | 118 ms, now 17 ms |

A send to one device and to the user's second device took 15 ms with 200 chats,
and to two devices and the second one 19 ms. That was measured later, in the same way.

What is left is four flushes to the drive: the chat's file, the directory, the
index, and the directory again. It no longer grows with the number of chats.
Taking apart an existing vault of 200 chats takes 0.7 s, once.

**How chats are kept apart.** The core compares the generation it made with the
one before and hands the store each part that differs: a contact with their chat,
a group's MLS state, an unused KeyPackage, or a person. Nothing has to report a
change, so nothing can forget to. The store writes the changed parts to new files
and then replaces the index that names every part. A store may also keep taking
the whole checkpoint as one object, in the format every release has read. The app
does, so its `CoreCheckpointStore`, its phone move, and an import did not change.

The core holds at most 1,024 contacts, and each device counts as one, so 341
people with three devices each fill it. At 34 KB for each chat, that is about
35 MB of the 64 MiB checkpoint. All chats also share one budget of 1,024 outbound
items and 16 MiB, and one contact may use a quarter of it (#326). A client that
is over a limit still opens and can shrink. The core also holds at most 1,024
device lists. One takes 3.5 KB with one device and up to about 9 KB with eight
large cards.

The core sends to all of a person's devices in one command and opens a chat when it
is first used. [What waits](#when-a-device-takes-nothing) for a device is stored
apart from the chats, once for all devices.

**A bug, since fixed.** If a contact's KeyPackage arrived before the host vouched
for them, the core filed them as a message request, `add_vouched_contact` did not
raise it, and every send failed. #325 fixed that. #329 then made the core hold
what such a contact sends until the user adds them.

### Not proven

- iCloud Keychain and CloudKit on real devices, and on a Mac.
- Send time on a phone.
- How well delays hide the link between sender and recipient.
- A new device cannot tell a ghost that is listed as older from a real older device.
  [What it does about that](multi-device-history.md#the-transfer).
- The ProVerif models of later units.

## Formal models

| Model | Change |
| --- | --- |
| `device_list.pv` (D2 and D3, done) | A client accepts only a list the directory signed, never an older one, and only the directory's list after a key is dropped. A device joins a person only if both the list and the device say so. A device shows only payloads for its own account. Only an older device rejects another. A copy comes from a device the user added. A documented gap: a dishonest directory adds a device. |
| `device_approval.pv` (D9, done) | A person who compares the codes approves only a device they hold. Old messages go only to the member id on the approved prompt, and nobody else learns them. The directory controls the list and the network. A documented gap: false history to the new device. |
| `linked_devices.pv`, `device_linking.pv`, `device_linking_other_way.pv` (D11, done) | See [Link devices without a directory](linked-devices.md#formal-models). |
| `sealed_history.pv`, `sealed_history_names.pv` (D4, done) | The store learns no entry, cannot forge or move one, and cannot tell which message an entry is. A removed device without the new key reads nothing new. An imported edit counts only from the original's sender. Two documented gaps: a removed device that still gets the synced key, and one that writes under the old key. |
| `first_contact.pv` | The person header (D2, done), and a list on the first payload (D3, done) |
| `message_changes.pv` (D3 and D7, done) | An edit or delete needs a device of the same person, in 1:1 chats and in groups |
| `group_devices.pv` (D6, done) | A device enters a group only as a person whose list names it, and only if it agreed to. It leaves only by a list that drops it, or on the signed word of an older device. |
| `lost_admins.pv` (done) | Admin devices leave without an admin only by newer lists that name none of them. Nothing in the old mailbox, or by a lost device, is followed after. |
| `group_coordination.pv` (D6, done) | Recovery counts persons. Nobody acts as the permanent controller of a version 5 group. |
| `welcome_drop.pv` (D6, done) | A member may pass on a Welcome's notice. |
| `sealed_sender.pv`, `sealed_sender_unlinkable.pv` | No protocol change. The README states that they do not cover timing. |

## Security model wording to add

For `docs/SECURITY_MODEL.md` §4, when the code lands:

> A host's directory can list several devices for one account. Whoever controls
> the directory or its signing key can add a device that reads new messages in
> that account's chats, writes as that person, and uses their group roles. A chat
> shows a notice when a list adds a device to the one it held. The device never receives old
> messages unless the user approves it on a device they already have and the
> codes match, or it holds the user's history key or recovery key. A person is
> shown as verified in person only while every one of their devices is.

For a new section on history:

> An app can keep history in the user's iCloud. The SDK seals each entry before
> CloudKit gets it, with or without Advanced Data Protection. Apple sees the
> number, padded size, and times of entries. The history key is the only Pigeon
> key that syncs, through iCloud Keychain. Anyone who controls a device in the
> user's iCloud Keychain can read that history, including a device the user
> removed from the app's account but not from their Apple Account.

`AGENTS.md` changes with the same pull requests. "Do not add cloud sync" gains
"except history sealed by the SDK (ADR 0018)". The Keychain rule gains "the
history key is the only synchronizable item".

## Implementation pull requests

Each needs `scripts/check.sh --all` and `scripts/e2e.sh`. None touches a host's
repository.

| Id | PR | Depends on |
| --- | --- | --- |
| D2 | `feat(core): signed device lists and persons`. `device_list.pv`, golden lists under `proto/`. The vouching fix landed in #325. | R2 |
| D3 | `feat(client): send 1:1 messages to every device`. The signed list on a first payload. One command per message, chats stored apart, own-device copies, notices, rejection. Gate: one send with 200 device chats takes under 50 ms on the machine above. Done: 19 ms to a person with two devices and the user's own second one. | D2 |
| D4 | `feat(client): sealed history entries`. Format, merge, deletion, local store. `sealed_history.pv`. Done. | D2 |
| D5 | `feat(sdk): sealed iCloud history`. Keychain key, `CloudHistoryStore`, the synchronizable lint, the plaintext test. Done, apart from a run on two real devices and a Mac. | D4 |
| D6 | `feat(core): groups of persons`. Policy version 5, `SyncDevices`, `RejectDevice`, model changes. Done. | D2 |
| D7 | `feat(client): keep group devices in step`. Sync, notices, held groups, `MemberRef` in group events, group history by person. Done. | D3, D6 |
| D7b | `feat(client): keep a group whose only admin lost their phone`. Two commits, a new mailbox, `lost_admins.pv`. Done. Release it with D6 and D7. | D7 |
| D8 | `feat(sdk): device lists in Swift and Python`, with the directory guide and signing samples. Also `Group.persons`, `Group.held`, and `refuse_group_change`. Done. | D3, D7 |
| D9 | `feat(sdk): approve a device for old messages`. `device_approval.pv`. Done. | D3, D4 |
| D10 | `feat(sdk): recovery-key backup`. Done. | D4 |
| D11 | `feat(sdk): link devices without a directory`. `linked_devices.pv`, `device_linking.pv`, `device_linking_other_way.pv`. Done. | D8, D9 |
