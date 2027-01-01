# Link devices without accounts

If your app has no accounts, a user can still chat from several devices as one person.
They scan a QR code on the new device with a device they already have. Contacts and
new messages then reach both.

If your app has accounts and a server, use [signed device lists](directory.md) instead. A
device cannot do both: one that has an account is refused here, and a linked one gets no
account.

The code comes from tests that run in this repository. In Rust, `Client` has the same
calls, and takes and returns a `MemberId` where the packages use text.

## What you ask users to trust

Each of the user's devices can link another, and can remove any other. No server takes
part, and there is no main device.

- **Whoever holds an unlocked device of the user can link one of their own**, and can remove
  the user's other devices. Ask for the passcode or biometrics before `confirmLink` and
  `unlinkDevice`. Your app must do this. The client cannot.
- **A user can be talked into linking a stranger's device.** They would scan a code that
  the stranger sent, and confirm. A new device needs no confirmation: if it scans a stranger's
  code with `scanLinkAsNew`, it joins the stranger. Say in the prompt that the device will read new messages.
- A relay or a contact cannot add a device, and cannot remove one.
- A removed device can never come back with the same identity.

## Turn it on

Call `readLinkedDevices` before linking, which is refused without it. It stays on from then,
also after a restart, and calling it again does nothing.

It also shows contacts who linked their devices as one person. **So call it only if your
app shows `DevicesChanged`** ([what contacts see](#what-contacts-see)). A contact can add a
device at any time, and the user must see that. This matters even if your own users never
link one. Without the call, your app chats on with the device it knows.

## Link a device

| Step | New device | Device the user has |
| --- | --- | --- |
| 1 | Call `offerLink`, and show `text` as a QR code | |
| 2 | | Scan it, and call `scanLink` |
| 3 | Ask for the code | Show the code |
| 4 | Call `enterLinkCode` with what the user typed | |
| 5 | Say "Confirm on your other device" | Ask the user, then call `confirmLink` |
| 6 | `linkedDevices` lists it | `linkedDevices` lists the new device |

Start the client on both devices first: they talk through the user's relays. That can take
a minute or two.

`pendingLink` says which step it is. There is no event for a new step. After
each `eventsReady`, read the events as always, then ask again. Ask again after your own calls
too: they change the step at once.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveLinkingTests.swift:step"
```

```python
--8<-- "sdks/python/tests/test_live_linking.py:step"
```

`isLinked` is for the new device. On the device the user has, keep `device` from
`pendingLink`, and look for it in `linkedDevices` once `pendingLink` is empty. After
`confirmLink` the step there is `Finishing` until a relay has the notice for the new
device. Ask the user to keep your app open until then. `cancelLink` no longer undoes the link
then. It only ends this step, for a user who does not want to wait.

Then, on the device the user has:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveLinkingTests.swift:confirm"
```

```python
--8<-- "sdks/python/tests/test_live_linking.py:confirm"
```

### If the device the user has cannot scan

A computer may have no camera. Then it shows the QR code, and the new device scans it.

| Step | New device | Device the user has |
| --- | --- | --- |
| 1 | | Call `offerLinkAsExisting`, and show `text` as a QR code |
| 2 | Scan it, and call `scanLinkAsNew` | |
| 3 | Show the code | Ask for the code |
| 4 | | Call `enterLinkCode`, ask the user, then call `confirmLink` |

`pendingLink` and the prompts are the same. The code is always typed on the device that showed
the QR code.

- **Offer `scanLinkAsNew` only where the user sets up a new device.** Nothing is asked on it,
  and someone could show the user a code of their own. It fails on a device that was
  used already: one with contacts, groups, or blocked people. That one links with `scanLink`
  or `offerLink` instead.
- **Offer linking before the user adds contacts on a new device.** A device in use and one that
  is linked already cannot be put together from the first one's side. If the linked one has no
  camera, erase the new device's identity there, or use another of the user's devices that
  can scan.
- `scanLink` refuses this code, and `scanLinkAsNew` refuses the other one.
- If neither device has a camera, link both to a phone. Do not offer to paste the text: a
  stranger could send one.

### What the screens must do

- **Show the QR code only on the screen.** Do not log it, copy it, or send it. It works once,
  for five minutes.
- **Scan it with your own scanner, on a screen for linking.** Do not accept it from a link, a
  chat, or the scanner for contacts.
- **Let the user type the code.** Never send it to the new device yourself. Someone who
  took a photo of the QR code can answer it first. The user's own device then shows no
  code, and that is what stops them.
- **Say what the prompt means**, for example:

> **Link "Sam's iPad"?**
> It will read new messages, write as you, and can link or remove your devices.
> Only continue if you are setting up this device now.
> [Link] [Cancel]

- **The name is what the other device claims.** Do not present it as checked.
- Call `cancelLink` when the user leaves the screen before the code was typed. After that,
  call it on the new device, where the step is `Finishing`, only if the user says so. A restart ends a link too, unless the
  new device has agreed already.

- If the user cancels on the new device after the code was typed, it is not linked, whatever
  the other device does. If the other one had confirmed by then, it still lists the new
  device. Remove it there. To link it after all, it then needs a new identity.

After three wrong codes, or five minutes, the link is over: `pendingLink` is empty, and
`linkedDevices` does not list the new device. Show a new QR code to try again. Once the right code was typed, the new device
belongs to this user, and can never be linked to someone else. Only a new identity can.

## What the new device gets

- The user's contacts and blocks, and the other devices get the ones it had. Contacts are
  not verified there, because this device compared nothing.
- New 1:1 messages, and a copy of what the user sends on their other devices, as an
  `OwnDevice` event.
- The groups that hold people, and the others in which one of the user's devices is an admin. The
  new device has the user's role.
- **No old messages.** Offer one of these: [approval on another
  device](history.md#send-old-messages-to-a-new-device), where you skip the step with the
  account's list; [history in iCloud](icloud-history.md); or the [recovery
  key](history.md#give-the-user-a-recovery-key).

What the user changes about contacts later, such as accepting or blocking one, reaches
their other devices as well.

The name on a device's card is what contacts see for it. `setName` changes it for one
device. Up to 8 devices can be linked.

## People who already use your app

Any client can link its first device. The user keeps their identity, chats, contacts,
and groups, and nothing is converted. If your app holds the identity keys
([`HostKeyedVault`](https://github.com/isaiah-harville/Pigeon/blob/main/sdks/swift/Sources/PigeonClientSDK/HostKeyedVault.swift)), it needs no new key: links are signed with the root key.

**Moving to a new phone is something else.** `exportState` and `importState` give the
same identity to a phone that replaces the old one, which then stops. Linking adds a device
with an identity of its own. Offer both, and ask: "Will you keep using your old phone?"

- A linked phone that moves stays the same one of the user's devices, and nobody gets a
  notice.
- A phone that is linked already cannot take a move. Remove it on another device and reset it
  first.
- To use the old phone again beside the new one, reset it and link it.

## Remove a device

List the devices from `linkedDevices` in your settings. Any of them can remove any other,
or itself.

A device that the lost one linked goes with it, because a thief may have linked it. So
ask which ones the user still has:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveLinkingTests.swift:remove"
```

```python
--8<-- "sdks/python/tests/test_live_linking.py:remove"
```

Contacts stop writing to the removed device once they hear, which is at once if both
are online. `Unlinked` names what the client cannot do:

- **`notTold`** has the contacts whose app has not shown that it understands linked
  devices. Such an app goes on writing to the removed device if that is the one it knows.
  Tell the user to contact them another way.
- **`stillInGroups`** has the [groups](#groups) that the removed device stays in and reads for
  now. If it owns a group of devices, nobody can take it out. Offer to
  [upgrade the group](#upgrade-an-older-group) if `groupUpgrade` says `ready`, and to make a new
  group if it does not. In the others, tell the user to ask an admin to remove it. The app of an
  admin who turned linked devices on does that by itself. A group that holds people is in this list
  if the user is no admin of it, or if the device never ran there after it was linked.

The client knows only the groups that the device in the user's hand is in. If the lost device was in
others, the user asks an admin there.

| What happened | What to do |
| --- | --- |
| A device is lost | Remove it on another one. |
| It is found again | Reset it. With its new identity, link it as a new device. |
| Every device is lost | Nobody can vouch for a new one. The user starts with a new identity and adds their contacts again. |
| A thief removed the user's devices first | The user meets each contact again. The contact deletes the user, and adds the real device's card. |

If two devices remove each other, each contact goes with the first removal it hears.
With a third device, a contact can hear both, and then both are gone.

## What contacts see

The first time, `ConversationRenamed` moves the chat from the device to the person. Each
change then raises `DevicesChanged` in the chat. **Show it.** For linked devices, the
directory in `account` is `linked-devices.pigeon`, which is not a name to show.

`person` lists the devices of someone, and has no `account` for them. A person is
[verified](trust.md) only while the user has compared safety numbers with each of their
devices, so linking a device takes that away until the new one is compared. A contact
learns how many devices the user has, their names, and their relays.

An app on an older SDK, or one that did not turn this on, goes on chatting with the device it knows. The new
device comes to it as another contact, with a message request.

## Groups

A new group holds **people** if the apps of all its members call `readLinkedDevices`. `persons`
of the group then lists who is in it, and each person's devices follow by themselves:

- A device that a member links joins without anyone approving it, once an admin's app is online.
- A device that is removed leaves, also if it owned the group. The person's other devices go on
  with the same role.
- `GroupDeviceChanged` tells everyone. Show it.
- Leaving, or removing someone, takes out all of the person's devices.
- **Someone whose app is older, or did not turn this on, can't be added later.** `addGroupMember`
  returns, and then `GroupInviteeNotAdded` says why. Offer to make a new group with them.
- `isConfirmed` is false for a person until one of their devices has shown the group that the
  others are theirs. Show their devices as unconfirmed until then.

A new device waits if the user links it and closes the app at once, so keep both open until the
link is done. Revoke the group's invite links after a loss, because a thief who saw one can ask to
join as a stranger.

**Every other group holds devices**, and `persons` is empty: one made before, and one with a member
whose app is older or did not turn this on.

- `createGroup` adds each device of every person you pass, and the user's own.
- `addGroupMember` adds all devices of the person that are not in the group yet. Offer it
  when a member links a device and the user is an admin: only an admin decides who joins.
- `removeGroupMember` for one device of a contact takes out their others too, unless they
  are the owner's.
- If a user is in a group but no admin, their new device waits until an admin adds it.
- **Leaving takes out one device only.** Leave on each device.

### Upgrade an older group

The owner can replace a group of devices with a new one that holds people. Offer it where
`groupUpgrade` says `ready`, and ask first:

> **Upgrade "Birds"?**
> A new group with the same name and people takes its place, and everyone's devices work in it.
> Old messages stay in this one, and nobody can write here afterwards.
> [Upgrade] [Cancel]

Then call `upgradeGroup`. The rest happens by itself once every member's app reads linked
devices and has answered, however long that takes. `cancelGroupUpgrade` stops it until then.

- **It never leaves an older app behind.** `waitingFor` names the members it waits for. Until they
  update, or the owner removes them, everyone goes on in the group they have.
- **Every member's app must show it.** No event announces it, so read `groupUpgrade` each time you
  have read the events, and show a line in both chats:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LiveLinkingTests.swift:upgrade"
```

```python
--8<-- "sdks/python/tests/test_live_linking.py:upgrade"
```

- **It is a new group with a new id**, and raises `GroupCreated`. Link the two chats with
  `otherGroup`, and keep the old one readable. Sending there fails.
- Admins stay admins. Invite links stop, so the owner makes new ones. If your app marks a whole
  group as verified, start over in the new one.
- **If the device that owned the group is lost**, remove it, then upgrade the group on another of the
  owner's devices that is in it. The lost one is left behind. If the owner has no other
  device there, nobody can upgrade the group. Offer to make a new one with the same people.
- A thief who has one of the owner's devices can do this too, and take along the members who have not
  heard that it was removed. So show who was left out: `onlyHere`.

A file or a message in a group shows the device that sent it. File it under the person by
the contact's `conversationId`.
