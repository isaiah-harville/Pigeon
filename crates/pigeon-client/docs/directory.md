# Give each account several devices

If your app has its own accounts, a user can chat from a phone, a tablet, and a
computer as one person. Your server signs a list of each account's devices. Your app
gives the lists to the client. The client then does the rest: messages go to
every device, groups hold every device, and a chat shows when a device that it knows of
comes or goes.

If your app has no accounts, users can [link their devices](linked-devices.md) themselves.

This guide covers your server, your app in Swift, Python, or Rust, and what to do when
a phone or a key is lost. The code comes from tests that run in this repository.

## What you ask users to trust

**Whoever controls your server or its signing key can add a device of their own to any
account.** That device then reads the account's new messages, 1:1 and in groups, and
writes as that person. In a group it has the person's role. Users cannot prevent
this. They can see it, with these limits:

- A client shows a notice when a list differs from the one it holds. The first list it
  gets for an account may have no notice, so a device added before that is shown only among
  the person's devices.
- Your server can give one user a list and hide it from another, such as the account's
  owner. The owner's client then asks for a newer list with `DeviceListWanted`, but it
  cannot tell that the server is hiding one, so the owner gets no notice.
- A user can reject a device with **Not mine**, but the server can list another one.

Your server cannot do these things:

- Read messages. It holds no message and no message key.
- Read old messages with a device it adds. A new device gets only what is sent
  after it was listed, unless the user [approves it](history.md#send-old-messages-to-a-new-device)
  on a device they already have. That is safe if the user compares the codes.
- Bring back a device it dropped by sending an old list. Clients refuse a lower
  version.
- Make its own device count as [verified in person](trust.md). A new device takes
  that level away from the person until the user compares safety numbers again.
- Make a stranger a contact, or lift a block.

It can also leave a lost device on a list, sign no new list, or list nobody. It learns
which account looks up which, and which relays each device uses.

Say in your app that your service vouches for people's devices. Do not say that nobody
but the two people could ever read a chat.

## On your server

### Make a signing key

A signing key is an ML-DSA-65 key made from a 32-byte random seed, for example from
`openssl rand -hex 32`. Keep the seed in your secret store. It is as sensitive as
every account together, so give it to the one service that signs lists. Put the
1,952-byte public key in your app.

Choose a name for your directory, such as `Example Accounts`. Users see it. It must
never change, because it is part of each person's id.

### Store one list for each account

| Field | What it is |
| --- | --- |
| Account id | A stable id. Everyone the user writes to learns it, so do not use an email address or a phone number. |
| Version | Starts at 1 and rises with every change to the list. |
| Issue time | Unix milliseconds on your clock. It decides nothing. |
| Devices | 0 to 8 devices. Each has its contact card, byte for byte as uploaded, its member id, and its added version. |
| Signed list | The bytes you signed for this version. |

**A device's added version is the list version that put it on the list.** It stays the
same while the device is listed, also when its card changes. If you drop a device and
list it again later, it gets the version that lists it again, not its old one. That is
how the device learns that it was off the list, so it can join its groups again.

Change a list in one transaction that locks the account. Two requests that sign two
different lists with the same version look like an attack to clients.

The device uploads its card after the user signs in, over your normal authenticated
API. Accept it only for the account that is signed in. Check that it is a card, because
clients refuse the whole list if one card is malformed.

### Sign the list

The list is a protobuf message, `DeviceList` in
[`person.proto`](https://github.com/isaiah-harville/Pigeon/blob/main/crates/pigeon-core/proto/pigeon/wire/v1/person.proto),
with its devices sorted by member id. The signature is ML-DSA-65, with an empty
context, over `pigeon.device-list.v1` and the encoded list.

In Go 1.27 or newer, with the standard library's `crypto/mldsa` and
`google.golang.org/protobuf`:

```go
--8<-- "proto/directory/go/directory.go:sign"
```

In Python, with `cryptography` 51 or newer and `protobuf`:

```python
--8<-- "sdks/python/tests/directory_server.py:sign"
```

[`directory.go`](https://github.com/isaiah-harville/Pigeon/blob/main/proto/directory/go/directory.go)
and
[`directory_server.py`](https://github.com/isaiah-harville/Pigeon/blob/main/sdks/python/tests/directory_server.py)
are the full samples. They also check cards, sort devices, and set versions. Make
the Python classes from Pigeon's schema:

```sh
schema=crates/pigeon-core/proto/pigeon/wire/v1
python -m grpc_tools.protoc -I "$schema" --python_out=. person.proto identity.proto
```

Sign each version once. Store those bytes, and serve them every time. Clients name a
list by the hash of its encoding, so a second encoding of one version can look like a
second list.

For a server in another language, test against the
[golden lists](https://github.com/isaiah-harville/Pigeon/tree/main/proto/directory/device-list-v1).
They hold inputs, exact bytes, and signatures, and lists that clients must refuse.

### Publish a new list

Raise the version, sign, and store when one of these happens:

- A device signs in for the first time, or signs in again after you dropped it.
- A device uploads a new card, because the user changed their name or relays.
- The user signs out on a device, removes one, or loses one.
- You have not seen a device for 60 days.

Serve the newest list of any account to any signed-in user of your app. Then tell
the apps of the user and their contacts that it changed, if you have a push channel or
a socket. Clients also find out alone: they ask for a list again after 24 hours, and
sooner when someone they chat with holds a newer one.

**A restored backup can bring back a lost device.** It holds devices that were dropped
after the backup, and lacks the ones added since. Keep a log of list changes and ended
sessions outside the database. After a restore, and before you serve any list:

1. Apply the logged changes and end the logged sessions again. If you have no log,
   list no devices and end every session. Each device is then listed again when its user
   signs in on it. Until then nobody can write to that account, and groups remove its
   devices.
2. Raise every version well past the highest one you could have signed.
3. Give every device that comes back after a drop the new version as its added version.
4. Sign and store every list.

## In your app

Swift and Python have the same calls with their own spelling, such as `pinDirectory`
and `pin_directory`. In Rust, build a `PinnedDirectory` from `pigeon_core`, and pass a
`PersonId` where the packages take a person id as text.

### Pin the directory

Pin your directory's name and public key each time you open the client, before
`start`. The key belongs in your app, not in a download, because it is what your lists
are checked against.

```python
--8<-- "sdks/python/tests/test_live_persons.py:pin"
```

In Swift:

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LivePersonTests.swift:pin"
```

### Sign a device in

Tell the client its account, upload its card, and apply the account's own list. The
card is this device's entry: your server reads the member id from it.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LivePersonTests.swift:sign-in"
```

```python
--8<-- "sdks/python/tests/test_live_persons.py:sign-in"
```

Take the account id from your own sign-in, never from a list. A client keeps its
account for good. For another account, create another client in another storage
directory. Upload the card again after `setRelays` or `setName`.

If your app keeps history with the client, the new device can then [ask for old
messages](history.md#send-old-messages-to-a-new-device).

### Start a chat and send

Apply a person's list, add them, and pass their person id as the member id to every 1:1
call that sends. Before you send, fetch the lists that `listsToRefresh` names. If your
server cannot be reached, send anyway.

```swift
--8<-- "sdks/swift/Tests/PigeonClientSDKTests/LivePersonTests.swift:chat"
```

```python
--8<-- "sdks/python/tests/test_live_persons.py:chat"
```

Call `addPerson` only when the user picked the person. The user then gets that person's
messages without a message request. The other person still gets a request, unless they
added the user too, so show `requests` and offer `acceptRequest` and `declineRequest`. On
a user's new device, call `addPerson` for the people they already know. Each device of a
person joins `contacts` when it has written back, with their `account` set. To make a
group, pass one contact with an open chat for each person. [Groups of
people](trust.md#groups-of-people) says what happens then.

File a chat under the `conversationId` of its events and contacts, which is the same
for all of a person's devices. In a group, show and count people by
`MemberRef.author()`.

### Keep lists current

Fetch and apply an account's list when:

- your server says that it changed,
- a `DeviceListWanted` event names it, or
- `listsToRefresh` names it before a send.

| Error | What it means |
| --- | --- |
| `Outdated` | The client already has a newer list. Do nothing. |
| `Untrusted` | No pinned key signed the list. The app is older than your last key change, or someone else made the list. |
| `Invalid` | Your server broke the format, or signed two lists with one version. Fix the server. |
| `Refused` | A step is missing, such as pinning the directory, or this client belongs to another account. |

A refused list changes nothing.

### Show people their devices

- **When a chat starts, show the person's devices** from `person`. The first list
  may raise no event.
- **In a chat, show every `DevicesChanged` event**, and in a group every
  `GroupDeviceChanged`. A new phone looks like this, and so does a device that your
  server added without the user. When `all_replaced` is set, say that every device is
  new, because no older device can confirm them.
- **In settings, list the user's own devices** from `person`, with the person id of
  `account()`. Offer **Remove** for a lost device, which your server handles, and
  **Not mine** for one that the user does not know.
- **Not mine** calls `rejectDevice`. The user's devices and contacts then stop writing to
  that device. Only a device that was on the account first can reject another, and the
  rejection counts only while the device that made it is on the list. So take a rejected
  device off the list on your server too, before you drop the device that rejected it.
- **Next to a contact, show how the user knows them.** `Person.is_verified` is true only
  while the user has compared safety numbers with every one of their devices.
- **`DirectoryConflict` means that your server signed two different lists with one
  version.** Show it prominently. It is a fault in your server or an attack.
- When `this_device_removed` is set, this device is off the user's list. Tell them, and
  offer to sign in again.

## When something is lost

### A lost device

1. Drop the device from the list at once, with any device that it rejected. Sign, and
   store.
2. End its session on your server, so that it cannot upload its card again.
3. Tell the apps of the user and their contacts to fetch the list.

Clients stop writing to the device when they apply the list, and groups remove it. A
client that has not heard yet can send to it for up to 24 hours, so step 3 matters.
The lost device keeps what it already received. In a group, it has its owner's role
until the list drops it.

If the device is found, let it sign in again. It is then listed again, with a new added
version.

### A closed account

Publish one more list, with no devices, and keep serving it. Groups remove the
account's devices, and nobody can write to it. If you delete the list instead, clients
go on with the last one they have. Never give the account id to someone else: to clients
it is still the same person.

If the account was the only admin of a group, the group goes on [without an
admin](trust.md#groups-of-people).

### A new signing key

Change the key without a day on which some apps cannot check your lists:

1. Ship an app that pins both keys, the old one first.
2. When every user has it, sign every stored list again with the new key. Keep the
   version, the time, and the devices, so that the encoded list stays the same.
3. Later, ship an app that pins only the new key.

A client that has only the old key throws `Untrusted` for the new lists. A group that
meets the new key stops there until the app decides. See [when a group waits at a
directory key](trust.md#when-a-group-waits-at-a-directory-key).

### A stolen signing key

Whoever has the key can list devices until your apps stop trusting it, and can sign a
version so high that yours no longer count.

1. Make a new key, and sign every list with it.
2. Ship an app that pins only the new key, and ask users to update now. The client then
   drops the old key's versions and takes the list that the new key signed.
3. Tell users to look through their devices, and to use **Not mine** for any they do not
   know.

There is no way to revoke a key in an app that is not updated.
