# Trust levels

Every contact has a trust level. It says why the user believes that the
contact's key belongs to the person they think it does. Show the level next to
every contact, in every screen where the user picks someone to message.

| Level | How a contact gets it | What to show |
| --- | --- | --- |
| `Unverified` | A card from a link, or a stranger's message request | "Not verified" |
| `DirectoryVouched { directory, account }` | Your app's key directory mapped `account` to this contact's card | "Vouched by <directory>" |
| `VerifiedInPerson` | A mutual QR swap, or a safety number that the user compared and marked | "Verified in person" |

In Swift, the levels are `.unverified`, `.directoryVouched(directory:account:)`,
and `.verifiedInPerson`.

A level only rises, and only through a deliberate step. Vouching never lowers a
contact that is verified in person, and re-adding a card never changes the
level. [ADR 0008](../adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)
records the design.

## Add a contact

- **In person.** Show the user's card as a QR code (`card` and
  `card::qr_payload` in Rust, `cardQrPayload()` in Swift). The other user scans
  it and calls `add_contact` with `mutual` set to `true`. Both sides do the same.
  The contact starts at `VerifiedInPerson`.
- **By link.** Share `card::share_link` (Swift: `cardLink()`). The receiver calls
  `add_contact` with `mutual` set to `false`. The contact starts at `Unverified`
  as an outgoing request, and the first message is a message request that the
  other user accepts or declines.
- **From your account system.** If your app has user accounts, your server can
  keep each user's Pigeon card. Look the card up by account id, then call
  `add_vouched_contact` with an `Attestation` of the card, your directory's
  name, and the account id. In Swift, conform to `KeyDirectory` and call
  `addContact(account:from:)`. The two users message directly, without a
  request, whichever of them adds the other first.

## What vouching trusts

A vouched contact is as trustworthy as the server that runs your key
directory. Whoever runs that server, or breaks into it, can return their own
card for any account and read the new chats that it vouches for. Comparing
safety numbers detects that. Keep the safety number (`safety_number`, Swift:
`safetyNumber(memberId:)`) reachable from every contact. When the user marks it
as compared, call `mark_verified` (Swift: `markVerified(memberId:)`) to raise the
contact to `VerifiedInPerson`.

Both users see the same safety number, at every trust level.

## When a directory changes a key

If your directory later maps the same account to a different member id, the
client does not replace the contact that the user knows. It adds the new member
as a separate `DirectoryVouched` contact, and leaves the old contact, its level,
and its chat unchanged. It then returns a `DirectoryKeyChanged` event that names
the directory, the account, and both contacts.

Show this event prominently. A reinstall on the other user's phone looks like
this. So does a server that swaps in its own key. If your app wants a stricter
rule, block the new member when the event arrives.

## When an account has several devices

This is available in Rust. The Swift and Python packages don't have it yet.

Your directory can sign a list of each account's devices
([ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)).
The client then sends each 1:1 message to every device of the person, and a copy to
the user's own other devices. Groups still take one device at a time. The two
packages already have the events, so that adding a directory later breaks nothing.

1. Generate an ML-DSA-65 key on your server and keep it in a secret store. Put its
   public key in your app.
2. Each time you open the client, pin your directory with
   `client.pin_directory(PinnedDirectory::new(name, keys)?)`. `PinnedDirectory`
   and the other types here are in `pigeon_core`. The name must never change. It
   is the directory name you pass to `Attestation`.
3. After the user signs in, call `client.set_account(account)`. Everyone this
   device writes to learns the account id, so use a stable id and not an email
   address. An identity keeps its account for good. For another account, create
   another identity.
4. Get the list for an account from your server and call
   `client.apply_device_list(&bytes)`. It returns the `Person`. Do this for the
   user's own account too.
5. When the user picks someone to message, call `client.add_person(&person.id())`.
   Then pass that id to `send_text` and the other 1:1 calls. They also take a
   `Contact`, and reach the same devices.
6. Before you send, fetch the accounts that `lists_to_refresh` names. If your
   server can't be reached, send anyway. Do the same when `DeviceListWanted`
   arrives.
7. When the user changes relays, upload the device's new card and publish the list
   again. A device's relays are the ones in the list.

`Person::effective_devices` names the devices that get messages, oldest first.
`Person::speaks_through` says whether a device has also named the account itself.
Until it has, its messages come from a contact of its own.

File a chat under the `conversation_id` of the event's `ContactRef`. It is the same
for every device of a person. See [events about people](events.md#people-with-several-devices).

**Show every `DevicesChanged` in the chat.** A new phone looks like this, and so does
a device that your server added without the user. If the account is the user's own,
offer **Not mine**, which calls `reject_device`. The user's devices and contacts
then stop writing to it. Only a device that the account had first can reject
another. `block_person` and `remove_person` cover every device.

A person is as verified as their least verified device. `is_verified` is true only
while the user has compared safety numbers with every one.

A list that is refused changes nothing. `DirectoryError::Older` means that your
server sent an old copy. `DirectoryError::Conflict` means that it signed two
different lists with one version. Treat that as a fault or an attack.

On the server, raise the version with every change, sort the devices by member id,
and store the bytes you signed. The
[golden lists](https://github.com/isaiah-harville/Pigeon/tree/main/proto/directory/device-list-v1)
show the format, and a server in any language can test against them.

## Blocked members

A directory cannot vouch for a member that the user blocked.
`add_vouched_contact` refuses it until the user unblocks that member.
