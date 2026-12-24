# 0018. One person uses several devices, each with its own identity

- Status: Accepted
- Date: 2026-12-21
- Amends: [0003](0003-mls-members-named-by-digest-with-keys-in-the-leaf.md),
  [0004](0004-one-to-one-chats-are-two-member-mls-groups.md),
  [0006](0006-a-headless-client-crate-owns-delivery-hosts-own-history.md),
  [0008](0008-directory-vouched-contacts-carry-their-own-trust-level.md),
  [0014](0014-message-changes-and-presence-ride-in-mls.md), and
  [0015](0015-blocking-reaches-into-groups.md)

## Context

Apps that embed the SDK (#263) want one person to chat from a phone, a tablet,
and a computer. Today a member id names one device. The relay mailbox address
is a hash of that device's root key, every MLS leaf is signed by it, and a
group accepts one leaf per member id. ADR 0008 adds a second key for the same
account as a separate contact.

The operator decided these points:

- A host's directory lists every device of an account. Clients add and remove
  those devices in existing chats with no step for the user. A chat shows a notice
  when a list changes the devices it knew.
- A new device never gets old messages on the directory's word. It gets them
  by one of three routes: sealed history in the user's iCloud, one tap of
  approval on a device the user already has, or a recovery key.
- History in iCloud is sealed by the SDK first, whatever the user's Advanced
  Data Protection setting.

The full design, the prototype output, and the sources for each precedent are
in [docs/design/multi-device.md](../design/multi-device.md).

## Decision

1. **Each device keeps its own root key, member id, mailbox, and MLS leaf.** A
   *person* is a layer above: a set of at most 8 devices. No private key moves
   between devices.
2. **A directory states a person's devices in a signed device list.** The list
   names the directory, the account, a version that only rises, and each
   device's card. The host's server signs it with ML-DSA-65, and the host app
   pins the public key, or two while the server changes keys. A person is named
   by directory and account, never by a key. Clients refuse a list with a bad
   signature or an older version. They compare the list with the chats they
   hold and apply the difference. A device speaks for the person only once it
   names the account itself, which its own host tells it.
3. **A 1:1 chat stays a set of two-member MLS chats, one per pair of devices.**
   The sending device encrypts each message once for every device of the peer
   and once for every other device of its own person, with one message id. No
   1:1 chat ever commits, and ADR 0016's seal key is unchanged.
4. **A group holds persons, and each person holds device leaves.** Group policy
   version 5 records each person's devices and gives the owner and admin roles
   to persons. Any member may ask for a change that makes a person's leaves
   match a newer signed list, and an admin's device commits it. The relay takes
   a new capability set only from an admin. Every member checks the list itself.
   The coordinator orders those commits as it does today.
5. **In-person trust stays with the device that earned it.** A person counts as
   verified in person only while every one of their devices is. A device the
   directory adds starts as vouched, so the person drops to vouched, with a
   notice.
6. **Old messages need proof beyond the directory.**
   - *Sealed iCloud history.* The SDK seals each history entry with
     XChaCha20-Poly1305 under a history key. The key is a synchronizable
     iCloud Keychain item. The sealed entries go to the host's CloudKit
     private database.
   - *Approval.* A device the user already has shows the new device's name and
     a code. The user compares the code with the new device's screen and taps
     once. The approval names that device's member id. The device where the user
     tapped sends its history, encrypted to that member id only.
   - *Recovery key.* A 256-bit key the user keeps opens a sealed backup in
     storage the host supplies. The backup holds history keys and history,
     never another key.
7. **Only the history key may sync**, with what a device needs to seal it to
   the user's recovery key: a public key and a MAC key. Neither opens anything,
   and the recovery key itself is never stored. Root, MLS, capability, recovery, vault,
   and list-signing keys stay `ThisDeviceOnly`.
8. **The SDK owns the history format; the host owns the storage.** The type a
   store receives holds only sealed bytes. The guides never ask a host to
   write message text to a database.

## What an attacker gains

The attacker controls a host's directory or its signing key.

- They can add a *ghost* device to an account. Contacts and groups then encrypt
  new messages to it, and it can write as that person and use that person's
  group roles. A chat or a real device shows a notice when a list adds a
  device to the one it held. The first list it gets for an account may show none,
  and a directory can give people different lists, so nobody can count on one.
- The ghost gets no old message. It has no history key from the user's iCloud
  Keychain, no recovery key, and no approval unless the user taps Approve on a
  prompt whose code does not match the screen in front of them.
- They can drop a person's real devices from the list, or never publish a
  removal. Dropping is shown in a chat that held the earlier list. Withholding is found when a chat
  peer quotes a newer list.
- If the user taps "Not mine", their devices stop sending to the ghost at once,
  and contacts and groups drop it. The directory can list a different ghost
  key, which starts a new notice and a new prompt. Only the host can end that.

The attacker controls iCloud but not the user's devices. They see sealed
entries, their padded sizes, counts, and times. They can delete or withhold
entries. They cannot read or forge one.

The attacker holds a device that the user removed from the account, still
signed in to the user's Apple Account. **It can read the sealed iCloud history,
including entries written after its removal**, because iCloud Keychain gives it
every history key. Removing it from the Apple Account ends that. Pigeon cannot.

The attacker controls the storage of a recovery-key backup, or the host's
account server. They see what iCloud would see, the date of each device's
sealed keys, and which of those belong to one recovery key. They read nothing
and cannot put another backup in its place. They can delete it, withhold
newer parts, or return an older one.

The attacker has a recovery key that the user replaced. With a copy of the
storage from before, they read what was sealed until then. They read nothing
that a device seals after it heard of the replacement.

## Alternatives considered

- **One root key with several leaves per member id.** The relay mailbox and
  every leaf binding come from the root key, so each device would need a copy
  of it. That breaks the rule that identity keys never leave the device, and
  two devices would share one mailbox and delete each other's messages.
- **One MLS group per 1:1 conversation, with every device in it.** XMTP runs
  direct messages as MLS groups. This shape needs a coordinator for every 1:1 chat, which shows the relay a
  lasting group with one capability per device. Its seal key would change
  with each commit. Fan-out needs none of that and is what Signal, WhatsApp,
  and iMessage ship.
- **Unsigned device lists over HTTPS.** Signal's server and Apple's directory
  work this way. Group members must all reach the same answer about whether a
  commit is allowed, so they need a statement they can each check.
- **MLS external proposals signed by the directory** (RFC 9420, 12.1.8). Each
  proposal names one group and epoch, so the directory would learn every
  group and when it changes. One signed list serves every chat, and the
  directory learns nothing.
- **Only admins add devices to groups.** A group whose owner reinstalls the app
  and has no other admin could never let the new device in.
- **Old messages for any device the directory lists.** No system we found ships
  this with end-to-end encryption and no approval or user secret. XMTP
  sends history to new installations by default, each of which the user's wallet
  signs for. Its own draft XIP-64 says that default "created an attack vector".
- **`CKRecord.encryptedValues` instead of sealing.** Those keys are exclusive
  to the user's devices only with Advanced Data Protection, which is off by
  default.

## Consequences

- ADR 0008's rule changes for accounts with a device list: a new key joins the
  person it belongs to, with a notice, instead of becoming a second contact.
  An account whose devices were all replaced at once gets a stronger notice.
- ADR 0014's sender check compares persons, so any of a person's devices can
  edit or delete what another sent. ADR 0015's block covers every device.
- ADR 0006 changes: a host that turns on SDK history no longer writes its own.
- A relay learns more. It sees messages of one size reach the same mailboxes
  together, which links a person's devices. The copies for the sender's own
  devices also link the sender to the recipient, which ADR 0016 hid.
  Separate connections and delays make that harder, not impossible.
- A group still holds 128 leaves, so 42 people with three devices each fill it.
- Each device chat adds about 34 KB of client state, and a send now rewrites
  all of it. The client must write once per message and store chats apart
  before fan-out ships.
- Clients at 2.5.0 and older see each device as a separate contact. They keep working,
  and they cannot join a policy version 5 group.
- Everyone a device writes to learns its account id, inside the encrypted
  message. A host should use an id that is not an email address.
- `AGENTS.md` changes when the history code lands: the ban on cloud sync gains an
  exception for sealed history, and the rule on Keychain sync names the
  history key.
