# Old messages on a new device

Issue #263, unit D1. This page is part of the
[multi-device design](multi-device.md), which defines its words and lists the
systems it follows. The decision is
[ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md).
Nothing here is built yet.

One entry format and one merge serve all three routes.

| Route | Key comes from | Entries come from | First in |
| --- | --- | --- | --- |
| Sealed iCloud history | iCloud Keychain | The host's CloudKit private database | D5 |
| Approval | A tap on an older device | That device, over the relay | D9 |
| Recovery key | The user | Storage the host supplies | D10 |

A host turns on any of them. With none available, a new device gets new
messages only.

## Entries

```rust
/// The only history type that can be serialized. It has no plaintext field.
struct SealedEntry { name: [u8; 16], key_id: [u8; 16], bytes: Vec<u8> }

/// Plaintext, in memory only. It implements neither Serialize nor Codable.
enum HistoryFact {
    Message { .. }, Edit { .. }, Reaction { .. },
    ReadUpTo { .. },      // one per device and chat
    Contact { .. },       // name, card, blocked; never above "vouched"
    MessageDeleted { .. }, // for everyone, or on this person's devices
    ChatCleared { .. },   // a chat, up to a time
}
```

- Sealed with XChaCha20-Poly1305 and a random 24-byte nonce, from the
  `chacha20poly1305` crate the vault already uses. The associated data is
  `"pigeon.history-entry.v1" || key_id || name`.
- Padded to a power of two, at least 256 bytes.
- `name` is the first 16 bytes of HMAC-SHA-256 over the fact's id. The HMAC key
  comes from the history key by HKDF. A store sees no message id or chat id.
- Every fact is written once and never changed. Two devices that write the same
  message use the same name, so either copy is right.
- Attachments are sealed again under a fresh key, in the chunk format of
  [attachments.md](attachments.md). Their bytes differ from the relay's copy, so
  the two stores cannot be matched. The entry holds the key. A photo therefore
  outlives the relay's 30 days.

**Merge** is a union by fact id. A deletion beats what it names, whatever order
they arrive in. The SDK checks an edit against the original's sender again when
it imports one. Imported messages keep a mark that says which device or store
they came from.

**The host's local copy** is the same sealed entries in an SQLite file. Its key
is the SDK vault key, `ThisDeviceOnly`. The SDK opens entries in memory. The
prototype opened 50,000 in 0.42 s on an M5 Pro. Search builds its index in
memory.

## Deleting

| Action | What happens |
| --- | --- |
| Delete for me, or clear a chat | The entries and their media are removed from every store. A sealed marker stays, so an offline device cannot bring them back. |
| Deleted for everyone | The same, and the marker shows "This message was deleted". |
| Ephemeral chat | Nothing is written to history. If timed messages are added later, they are left out too. |
| Delete the account's history | Every entry, marker, and key goes. |

Deleting asks CloudKit to delete a record. This design did not check how long
Apple's own copies last. They hold only sealed bytes.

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
time. It is one generic-password item, synchronizable, `WhenUnlocked`. Entries
that arrive while the device is locked wait in the local store and are uploaded
after unlock. Items are added, never changed, so two devices that each make a
key at the same time end up with both. Everyone writes with the newest, and the
lowest id breaks a tie.

**Does this fit the invariant?** `AGENTS.md` bars long-term private identity
material from iCloud. The history key is not identity material. It signs
nothing, opens no chat, and proves nothing to a peer. Every other key stays
`ThisDeviceOnly`. A lint in `scripts/check.sh` will allow
`kSecAttrSynchronizable` in one file only.

**The store.** The Swift package ships `CloudHistoryStore`, built on
`CKSyncEngine`. It uses its own CloudKit container, so it never meets a host's
SwiftData models. The host passes a container identifier and writes no storage
code. A test fills a store from the guide's sample and fails if any known
plaintext appears in it.

**What CloudKit still shows Apple:** how many entries exist, their padded
sizes, when each was saved and changed, the key id on each, and which iCloud
user owns them. That gives the rate of messages, but no text, name, chat, or
attachment type.

| Case | Result |
| --- | --- |
| iCloud Keychain off, or a different Apple Account | New messages only |
| Entries exist but their key has not arrived | The device writes locally, makes no new key, and reports `waitingForKey` |
| The user switches Apple Accounts | Upload stops. The app must ask before it uploads old entries to the new account. |
| The user resets iCloud Keychain | Devices make a new key and upload their local copies again |
| iCloud is full | Entries stay local, and the SDK emits `HistoryStoreFull` |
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
