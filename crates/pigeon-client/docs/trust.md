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

## What a new device of your user may read

A listed device gets new messages. It gets old ones only if the user approves it on an
older device, after comparing the code on both screens. Your directory's word is not
enough, and no trust level changes that. [Send old messages to a new
device](history.md#send-old-messages-to-a-new-device) shows the prompt.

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

Your server can sign a list of each account's devices
([ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)).
Each 1:1 message then goes to every device of the person, and a copy goes to the
user's own other devices. [Give each account several devices](directory.md) shows how to
sign the lists, use them in Swift, Python, and Rust, and recover from a lost phone or
key.

A list raises no trust level. A person is as verified as their least verified device:
`is_verified` is true only while the user has compared safety numbers with every
one. Whoever controls your server can add a device that reads new messages, so show every
`DevicesChanged` event in the chat, and offer **Not mine** for the user's own devices.

`Person` names the devices that get messages, oldest first, and says whether each has
named the account itself. Until a device has, its messages come from a contact of its
own.

If your app has no accounts, users [link their devices](linked-devices.md) themselves, and
the same rule holds: a new device is unverified, so the person is too.

### Groups of people

`create_group` makes a group of people, not of devices, when everyone's app pins the
same directory and you have applied each member's list. Pass one `Contact` for each
person. The client then does the rest:

- It adds every device of each person, and a new one after you apply a list that
  names it. That takes one or two minutes, because messages between a person's own
  devices are delayed so that the relay cannot link them.
- It removes a device that the list no longer names, at once.
- Owner and admin are roles of the person, so any of their devices can use them.

Apply new lists as for 1:1 chats. `DeviceListWanted` also names the members of a group
when the user writes there. Show `GroupDeviceChanged` in the group: whoever controls
your directory can add a device that reads new messages. **Not mine** works
here too.

`Group.persons` lists the people, their devices, and the devices still `missing`.
Ask `is_confirmed` before you show devices as someone's. A group holds
127 devices.

If anyone's app cannot do this, the group's members are devices, as before, and it
stays that way. Only the device that made or joined such a group is in it.
Someone whose app is too old cannot be added to a group of people. The user who tried
gets `GroupInviteeNotAdded` with the reason.

If a group's only admin loses their only device, list the next one in its place. The
members' clients take the lost device out, and the next one joins as the admin. Three things
are up to you:

- On the new device, call `add_person` for the people the user knows. It joins a group
  only when it has someone there as a contact.
- Take a lost device off the list at once. Until then, whoever holds it can use the
  admin's role.
- If the lost device is found and you list it again, give it a new `added_version`. That
  is how the device can tell that it was off the list, and it then joins its groups again.

If you close the admin's account, the group goes on without an admin, and `Group.admins`
is empty. People can write and leave, but nobody can add or remove anyone. Offer a new
group.

### When a group waits at a directory key

`GroupHeld` means that a change in the group came with a device list signed by a key
you did not pin. The client can't check the change, so it stops there. It sends and shows
nothing in that group until you decide. Other chats go on, and a restart
keeps the wait. `Group.held` shows it.

Compare `signer` with the id of each of your directory's keys: `directory_key_id` (Swift:
`directoryKeyId(key:)`, Rust: `PinnedDirectory::key_id`).

- If it is your directory's next key, pin it with the old one and call
  `pin_directory`. The group goes on.
- If it isn't yours, call `refuse_group_change` with the group and the signer. The
  client drops the change with a `GroupSecurityWarning`, and the group goes on without
  the admin who made it.

Decide within 30 days, because the relay keeps a group's changes no longer than that.
Tell the user that the group waits and why.

[A new signing key](directory.md#a-new-signing-key) says how to change your directory's
key so that no group waits.

## Blocked members

A directory cannot vouch for a member that the user blocked.
`add_vouched_contact` refuses it until the user unblocks that member.
