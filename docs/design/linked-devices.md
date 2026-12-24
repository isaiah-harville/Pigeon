# Link devices without a directory

Issue #263, unit D11. Decision record:
[ADR 0023](../adr/0023-linked-devices-vouch-for-each-other.md). It builds on
[Several devices per person](multi-device.md).

An app with no accounts has no server that can say which devices a person uses. Here
the person's devices say it themselves. One device shows a QR code and the other scans
it. The user types a code from the one that scanned into the other, and confirms on the
device they had. [Link devices without accounts](../pigeon-client/linked-devices.md) is the guide
for apps.

## Words

| Word | Meaning |
| --- | --- |
| Linked person | A person whose devices vouch for each other. A directory vouches for none of them. |
| First device | The device that linked the second one. Its member id names the person for good. |
| Link | One device's signed word that another is the same person's, with the other's signed consent |
| Removal | A device's word that another is not the person's any more. It is permanent for that key. |
| Statement | All links and removals that one device knows of, sent to a contact or an own device |

## Who signs

**Each device signs with the root key it already has.** The device that links signs a
link. The new device signs its consent. There is no key for the whole person.

| | One key on every device | A key on the first device only | Each device's own key (chosen) |
| --- | --- | --- | --- |
| Shipped in | iMessage, where the account key is in iCloud Keychain. Matrix, where devices share the self-signing key. | WhatsApp, where only the primary phone signs. Signal, where only the phone links. | Keybase, where any device's key can add or revoke another |
| A device is stolen | The thief can sign for the person until every contact takes a new key | Fine, unless it is the first device. Then nobody can remove it. | The thief can sign until another device removes the stolen one. Whoever removes first wins. |
| The first device is lost | No effect | The person starts over | Another device removes it |
| A private key moves or syncs | Yes, to every device | No | No |
| New key to protect | Yes | Yes | No |

The first column breaks the rule in ADR 0018 that no private key moves between devices.
The second fails the most common case, a lost phone. In the third, a thief with an
unlocked device can link and remove devices, the user's own included. That is as bad as
a stolen primary phone in WhatsApp, for any of the devices.
[What an attacker can do](#what-an-attacker-can-do) says what follows.

The root key keeps its Keychain class, `AfterFirstUnlockThisDeviceOnly`. It never
syncs, is never copied, and signs two new kinds of bytes, each with its own domain
string.

## Data shapes

```proto
message DeviceLink {
  bytes device_key = 1;        // root key of the linked device, 1,952 bytes
  bytes linked_by = 2;         // member id
  bytes link_signature = 3;    // by linked_by
  bytes consent_signature = 4; // by device_key
}
message RemovedDevice {
  bytes member_id = 1;
  repeated bytes kept_member_ids = 2; // devices it linked itself whose links stand
}
message LinkedDevices {
  bytes first_device_key = 1;
  repeated DeviceLink links = 2;
  repeated RemovedDevice removed = 3;
  repeated bytes contact_cards = 4;   // of the devices that are left
}
```

```text
link signature:    "pigeon.device-link.v1"         || first id || linked_by id || device id
consent signature: "pigeon.device-link-consent.v1" || first id || linked_by id || device id
```

Every id is 48 bytes, so no two inputs give the same bytes. WhatsApp also takes two
signatures, one by the account and one by the new device, before anyone talks to it.
Keybase calls the second one the reverse signature.

**The person's id is the account `(linked-devices.pigeon, <first device's member id in
lowercase hex>)`.** It goes through the same hash as a directory account, so every later
layer takes it as it is. A client refuses to pin a directory with that name, and refuses
any directory list or vouched contact that uses it. A linked person's id can therefore
never be a directory account's, and the reverse.

**A statement is not signed as a whole.** It travels in the sender's own MLS chat, which
already proves who sent it. Each device sends what it knows as its own word. A removal
has no signature for the same reason: a client acts on it only because a current device
says it, and a signature would let nobody do more or less.

### Which devices count

- A link *stands* if the device that signed it was never removed, or was removed with
  the linked one on the kept list.
- A device is *valid* if it is the first device, or if a valid device's standing link
  names it.
- A device is *current* if it is valid and not removed.

Links cannot say when they were signed. So without the kept list, removing a lost phone
would also remove every device the phone ever linked, or would leave whatever a thief
links next. With it, a link that a remover had not seen does not stand. The list names
only devices that the removed one linked itself, also those removed before it. So a
device stays when every device on its way to the first one is gone.

### Merging

Two statements merge into one state:

- The links are all links.
- The removals are all removals.
- For a device removed in both, the kept list is what *both* keep.

The order does not matter and repeating one changes nothing. A removed device never
becomes current again, so a late, repeated, or older statement brings nobody back. That
replaces the version number of a directory's list.

Keeping what either one keeps would be safer for the user's own tablet, and worse with a
thief: one device of the user's that had not heard of the thief's links yet would bring
them back. So a device can drop out when two others remove its linker at the same time
and only one knew of it. It was not removed itself, so any current device can link it
again with the same key.

A client takes a statement only from a device that is current in the state it holds, or
that a chain of standing links in the statement joins to that state. It takes the first
statement about a person only from a device that the statement itself makes current. A
removed device's statement is refused.

### Limits

- 8 devices when linking. Two devices that each link one at once can pass it, so a client
  accepts up to 12.
- 12 links when linking, and up to 16 in a statement. A removed device's link stays
  only while a current device's chain needs it, so each phone that is replaced by linking
  the next one costs one. Past 12, linking fails, and the user starts with a new identity.
- 256 removals when linking. A client that holds 400 takes no new links, but still takes
  removals of devices it holds, so there are at most 417.

A limit never refuses a removal of a device that the client knows. When a merge
passes a limit, the client applies the removals, keeps the links it already held, and
leaves out new ones. From the first statement about a person it takes 400 removals at most,
those of devices that a link names first, so made-up ones leave room for the real ones. A link is about 8.6 KB, so a person with two devices has a statement
of about 12 KB. The largest fits one relay entry, which a test checks. It is an entry of its own and never
part of a message.

A statement with a link that no current device needs is refused. Each honest statement
is trimmed to the links that are needed, and a loose one could join with another statement
into a device whose card nobody has.

A stranger's statement larger than 64 KB is ignored until the user accepts them.

### Lost statements

Each 1:1 payload between clients that can link carries the SHA-256 of what the sender
holds about the recipient's person. The recipient compares it with its own state and
sends its statement again if they differ, at most once a day to each contact. A
directory's stamps do the same job. A payload from a released client has no digest, so
this also tells who can read a statement. The hash goes only to a device that is one of that
person's. For anyone else who claims to be, it is empty, so nobody can test whom the
user knows.

Two cases stay open. A device that is removed gets one note, and never learns of it if that
note is lost, because the remover drops the chat. And a device whose chat with a contact
never opened cannot tell that contact anything; the person's other devices do.

## Linking a device

```text
new device                                      device the user has
offer_link(): shows a QR code
                                                scan_link(text)
            <---- opens an MLS chat ----------
            <---- hello: secret from the QR, commitment, first device's id
            ----- challenge: nonce ---------->
            <---- reveal: nonce --------------
                                                shows a code
enter_link_code(code): the user types it
            ----- consent ------------------->
                                                asks: link this device?
                                                confirm_link(device)
            <---- statement -------------------
is one of the person's devices                  tells the other devices and every contact
```

**The QR code holds** a fixed prefix, the new device's contact card, and 32 random bytes.
It is not a web link and has no URL scheme, so a phone's camera app opens nothing and
another app can't hand one over. Google described
[attacks on Signal](https://cloud.google.com/blog/topics/threat-intelligence/russia-targeting-signal-messenger)
that hid a linking URL behind a group invite page. The scanner for contacts refuses this
code, and the scanner for linking refuses everything else.

**It is bound to both devices.** The card names the new device's root key, so the chat
opens with that device or not at all. The secret shows that the other side saw the
screen. It works once: the new device answers the first device that has it and no other.
The code covers both member ids, the person's id, and both nonces.

**It lasts five minutes.** So does the handshake, counted again from the scan. When the
time is up, or on `cancel_link`, both sides delete the chat and the secret.

**The code** is made as in [approving a device](multi-device-history.md), under its own
domain strings: commit, then reveal, then three four-digit numbers. The commitment stops
a device in the middle from trying nonces until two codes match. The user reads it on the
device they have and types it on the new one. Three wrong codes end the link.

**The typed code protects the new device.** Someone who takes a photo of its screen can
scan first and try to link it to *their* person. The new device then waits for a code.
The user's own phone shows none, because the new device answered somebody else, so the
user has nothing to type. Matrix asks for a check code on the new device for the same
reason ([MSC4108](https://github.com/matrix-org/matrix-spec-proposals/pull/4108)).

**The device the user already has decides.** It signs nothing until the user confirms
there, with the new device's name on the screen. A host should ask for the passcode or
biometrics first.

**The consent is kept.** Before the new device sends it, it stores which person it agreed
to join. It never agrees to another one. If the last statement is lost, the chat stays and
the lost-statement rule fetches it. If the link was cancelled before the other device
confirmed, the user can show a new QR code and link to the same person.

**Cancelling on the new device closes the consent.** The other device may hold the signature
already, so the new one ignores a statement that names it until it agrees again. If the
other device confirmed at the same moment, it lists the new one until its user removes it,
and the new one needs a new identity to be linked.

A person can still be talked into scanning a stranger's code and confirming it. No
linking design we read prevents that. What is left is the prompt, the short life, and a
notice on every device and in every chat.

### When the device the user has cannot scan

A Mac may have no camera. Then it shows the QR code (`offer_link_as_existing`), and the new
phone scans it (`scan_link_as_new`). The new device sends the secret and its card, and the
existing one answers with the same hello. From there the handshake is the same, except for
where the code is typed.

**The device that scanned shows the code. The device that was scanned asks for it.** This is
Matrix's rule in MSC4108, which also lets either side show the QR code. Someone who takes a
photo of the Mac's screen can ask first, but the code is then on their screen and on no
device of the user's. If the Mac showed the code instead, whoever could see the screen could
type it. The Mac takes three codes, and still asks the user to confirm.

**The new device agrees when the other one says that the right code was typed.** It learned
that device's key from the screen, so it knows whom it answers. Until then the user can
cancel and link the other way. The risk is a user who is led to scan a stranger's code: the
stranger's device can say anything, so the new device would join the stranger. Three
things limit that:

- The two QR codes have different prefixes, and neither call reads the other's.
- `scan_link_as_new` refuses a device that has contacts, groups, or blocked people, so there
  is nothing for a stranger to learn. A device in use that can scan links with `scan_link` instead.
- A host offers it only where a new device is set up.

If neither device has a camera, there is no safe way to link the two. The text is too long
to type. A host must not offer to paste it, because a stranger can send a text to paste. The user links
both to a phone instead.

| The user has | New device | Who shows the QR code |
| --- | --- | --- |
| iPhone or iPad | Any | The new device |
| Mac with a camera | Any | The new device |
| Mac without a camera | iPhone or iPad | The Mac |
| Mac without a camera | Mac without a camera | Neither. Link both to a phone. |

### What the new device gets

- Every contact and block, as `ContactDecision` notes, with what the sender knows about a
  contact who is a linked person too. It tells the others of its own in return. A block on
  either one stands. "Verified in person" does not travel, because this
  device verified nobody.
- New 1:1 messages to the person, and copies of what the other devices send.
- Groups, as [below](#groups).
- Old messages only by the three routes that exist: approval on an older device, sealed
  iCloud history, or a recovery key. Linking alone sends none. For approval, a device is
  older than those that were linked after it, as each device saw it. The check that the
  host fetched the list in the last ten minutes does not apply, because there is no host
  to fetch from.

A device that has an account from a directory cannot link, and a linked one cannot take an
account. Two people who each have linked devices cannot become one. A device that was
removed cannot be linked again. It starts with a new identity.

## What a contact sees

Bob knows Alice's phone. Alice links a tablet.

1. The phone tells Bob in their chat. Bob's client checks that the statement comes from a
   device that it names as current, and checks every signature.
2. Bob's contact becomes a person with two devices. The host gets
   `ConversationRenamed` once and `DevicesChanged` with the tablet as added. Both exist
   for directory accounts, and the host shows a notice in the chat.
3. The tablet's trust level is `Unverified`. If Bob had verified the phone in person,
   that stays true of the phone, and **Alice is not verified any more**, because a person
   counts as verified only while each of their devices is. Bob verifies her again by
   comparing the tablet's safety number.

Bob needs no step to keep chatting. The phone that he trusts vouched for the tablet, and
he can see that it did.

If Bob has the tablet as a separate contact already, both chats become the person's, as
with a directory's list.

A device in the statement that Bob knows as part of a directory account or of another
linked person is left out. The rest of the statement counts. So does one that he
blocked, if Alice is already a contact. If she is a stranger, one blocked device on the
statement blocks the request, so linking is no way around a block. The stranger's device is
dropped and not added to the block list, which strangers could fill otherwise.

If Alice's devices removed each other, Bob's own devices can have heard different sides. Each
keeps what it heard first, also when they tell each other about Alice. If a third device of
Alice's is on both sides, both removals count, and that one is left.

Someone cannot pull Bob's phone into their own person. That takes a consent signed by
Bob's phone for that person. Nor can they join Alice's person at Bob's client. That takes
a link signed by one of Alice's devices.

## Removing a device

`unlink_device` works on any of the person's devices, for any other or for itself. The
call takes the devices to keep among those that the removed one linked, and removes the
rest with it. `linked_devices` says which device linked which, so the app can ask: "Your
old phone linked these. Which are still yours?" A device that a thief linked an hour ago
is on that list, and nobody but the user can tell it from their tablet.

The remover drops its chat with the device after one last note that tells it. It then
tells the person's other devices and every contact, without waiting for the next message.
Each device that hears it tells its own chats too.

| Case | Result |
| --- | --- |
| A phone is lost or stolen | Remove it on any other device. Contacts stop sending to it as each one hears. Until then their messages still reach it. |
| The lost phone is found | It is removed for good. Reset it and link it as a new device. |
| The user has one device, and it is lost | Nobody can vouch for a new one. The user starts with a new identity and adds contacts again. Old messages come back by iCloud history or the recovery key. |
| Two devices link or remove at the same time | Both changes stand, in any order. A device whose linker both removed stays only if both kept it. |
| Two devices remove each other | Each contact and device keeps the first removal it hears, and refuses the other device from then on. See below. |
| A device links another while it is being removed | The new one does not count, unless every device that removed the linker kept it. |
| An old or repeated statement arrives | Nothing changes. |

**No rule settles two devices that remove each other.** If the older device won, a stolen
first phone would always win. If both counted, a thief who was removed could still remove
everyone. The paper [ERA](https://arxiv.org/abs/2601.22963) shows that a removed admin can
date an action before its removal, and needs an outside party to order events. This app
has none. So the first removal heard stands, and contacts can end up on different sides.

**If a thief removes the user's devices first, the thief keeps those contacts.** Each
one sees a notice that names the removed devices, and the person stops being verified. To
get back, the contact deletes the person and scans the real device again. That forgets
the thief's word, and the real device's statement counts as the first one. A contact who
has several devices does it on each of them.

In a prototype, 12,000 random schedules of linking and removing ran with statements lost,
repeated, and reordered, half of them with a thief. Each ended with four rounds in which
every current device told everyone.

- Without a thief, all views agreed in 5,340 of 6,000 runs. The others had devices that
  removed each other, which the schedules do far more often than people. No run split
  where every device that removed another stayed.
- With a thief, all views agreed in 5,518 of 6,000. A device of the user's that was still
  linked at the end had removed the thief in 1,598 of them. In 125 of those, the thief or
  a device it linked still counted at somebody, who had heard the thief first.

`reject_device`, which a directory account uses for "Not mine", is refused for a linked
person with an error that names `unlink_device`.

## People who used the app before

Nothing is converted. An identity becomes a linked person when it links its first device,
and its member id is then the person's name.

- **Keys.** Links are signed with the root key, through the same interface as mailbox
  challenges. There is no list-signing key. A host that holds the keys itself (ADR 0022)
  adds no Keychain item, and the root seed stays `AfterFirstUnlockThisDeviceOnly` and never
  syncs.
- **Contacts** stay verified on the device that verified them. The new device knows them as
  unverified. To contacts, the user stops being verified until they compare the new device.
- **1:1 chats** go on in the chat they had.
- **Groups** stay version 4, as [below](#groups).

### Moving to a new phone

Moving an identity (`export_state`, `import_state`) and linking a device are different, and
both stay.

| | Move | Link |
| --- | --- | --- |
| Use it when | A new phone replaces the old one | The user keeps both |
| Identity | The same one, on the new phone | A new one for the new device |
| Old device | Stops for good | Goes on |
| Messages, groups, verification | All move | Contacts, new messages, and the groups where the user is an admin |

A linked phone that moves stays the same device of the person: same member id, same links,
and no notice to anyone. Its other devices go on with it. A link that is under way ends when
the phone moves. A phone that takes a move must be empty, so one that was linked already
cannot. It is reset first, and removed on the user's other devices. An old
phone that moved away has given up its identity. To use it beside the new one, reset it and
link it as a new device.

## Groups

The app's groups are version 4: each device is a plain member. A version 5 group needs a
directory that every member pinned, so linked people get version 4 groups only.

| Group | What happens |
| --- | --- |
| New group | The client adds every current device of each linked person, and the creator's own. |
| A group from before, and one of the person's own devices is an admin | That device adds the new device and makes it an admin too. |
| A group from before, and the person is a plain member | Nothing changes until an admin adds the new device, or the user opens an invite link on it. The admin's app gets `DevicesChanged` and can offer it. |
| A device is removed | The person's own admin device, or a contact's who is an admin, removes its leaf. |
| A device is removed, and it owns the group or no admin can act | **It stays in the group and reads it.** Version 4 has no way to remove or replace the owner. |

An admin's client never adds a contact's new device by itself. Only the contact says that
the device is theirs, and an admin decides who joins a version 4 group.

`unlink_device` returns the groups where no device of the user's can take the removed one
out, so the app can tell the user to make a new group where the stolen phone is the owner.
In the others an admin's app does it once it hears.

An admin's client takes out only devices that it saw leave the person: the removed one, and
those it had linked. It does not act on the bare word of a contact that some device was
removed, because that contact could name a stranger's. So a device that this client never
counted stays until an admin removes it by hand. Leaving a group takes out only the device
that leaves.

The client adds an own device once for each group. It does not add back what an admin took
out later. When an admin removes one device of a linked person from a group, all of the
person's devices in it go.

### The next unit: groups that know linked people

In a version 4 group two gaps stay: a plain member's new device waits for an admin, and a
lost owner's device cannot be taken out. A policy version for linked people would close both.
It is not in this unit, because it changes the group wire format, its models, and what a
relay registration holds.

- **A new group** would hold each person as version 5 does, with their statement in place of a
  directory's list. A commit that adds or removes a device carries the statement. Every
  member checks its signatures and merges it with what the group holds. Commits have an
  order, so a group would also settle two devices that remove each other.
- **An old group cannot change in place.** The relay's permanent controller is the owner's
  device and is fixed at registration. MLS also lets a group require an extension only when
  every member's leaf says that it supports it, and Pigeon's leaves say so only when they join.
- **So the way over is a new group.** The owner's app would found one with the same name and
  people once every member's app reads the new version, tell the old group, and close it. If one
  member's app is too old, the old group stays as it is. This follows MLS's reinitialization
  ([RFC 9420 §11.2](https://www.rfc-editor.org/rfc/rfc9420.html#section-11.2)). The
  user should agree to it first, because members verify a new group.

Until then, `still_in_groups` names each group where a lost owner's device stays.

Other members see the new device as another member, with the name on its card. A host can
file it under the person by its contact.

## Older apps

A released client drops the statement, which it can't read, without a trace. It keeps
the chat with the device it knows.

- It sees the new device as a separate contact, who arrives as a message request once the
  user writes from it. Until a contact has written back to it, the new device sends its card
  with each message, because without one a released client shows nothing.
- It sends only to the device it knows. The user's other devices do not get that message.
- Edits and deletes work from the device that sent the message.
- **It never learns of a removal.** If the only device it knows is stolen, it keeps sending
  there. `unlink_device` returns these contacts, so the user can tell them.

When a contact updates their app, their next payload carries a digest, and the statement
is sent again.

An app that has not called `read_linked_devices` ignores statements, also on the current
SDK. It behaves as an older app does. So a contact's person never changes in an app that
does not show it. Once called it stays on, because the app must go on hearing which devices
were removed. The Pigeon app has not turned this on.

## What others learn

- **The relay** learns what it does for directory accounts: entries of one size reach the
  same mailboxes within seconds. It sees no statement, name, or signature. During
  linking, it sees two mailboxes exchange about ten entries.
- **A contact** learns how many devices the person has, with each one's name, member id,
  and relays, which device came first and which linked which, and the ids of removed
  devices. The name on a card is what the user called the device, so a host should offer
  the person's name and not the model.
- **A stranger** who only gets a message request learns nothing about other devices until
  the user accepts them or writes to them.

## What an attacker can do

| Attacker | Can | Cannot |
| --- | --- | --- |
| Has the user's unlocked device | Everything the user can: read, write, link a device, and remove the others, which then have to win their contacts back one by one. Each step shows a notice on the user's other devices and in each chat. | Do any of it with a contact who heard first that this device was removed. |
| Has a locked device | Nothing through the app. | |
| Took a photo of the QR code, whichever device showed it | Scan first, within five minutes. The user's own device then shows no code to type, and linking fails. | Join the person, or get the new device to join theirs, unless they also get the user to type a code they supply. |
| Shows the user a code of their own | Get linked, if the user scans it with a device they have and confirms. Take a new, empty device into their own person, if the user scans it with that. | Do the first without a notice on each device and in each chat. Take in a device that has contacts or groups by a scan. |
| Runs the relay | Delay or drop a statement, so that some contacts keep sending to a removed device. | Add, remove, or bring back a device. Read a statement. |
| Is a contact | Know the devices and their ids. | Add a device to the person, or pull one of theirs into another. |
| Is a removed device | Tell someone who has not heard anything it could say before, also that the real devices were removed. Stay in a group that it owns or that has no admin who can act. | Change what anyone who heard believes. |

## What each choice follows

Each source was read on 23 December 2026.

| Choice | Follows | Differs, and why |
| --- | --- | --- |
| Any device adds or removes any other | [Keybase](https://book.keybase.io/docs/crypto/kbfs): sibling keys "all are equally powerful" | Keybase's server orders the changes in one signature chain. No server does that here, so changes merge. |
| A link and a consent, both signed | [WhatsApp](https://www.whatsapp.com/security/WhatsApp-Security-Whitepaper.pdf) (version 10): account signature and device signature. [Keybase](https://book.keybase.io/docs/crypto/key-exchange): signature and reverse signature. | Any device can sign the first one, not only a primary phone. |
| Either device shows the QR code, and the code is typed where that was shown | [MSC4108](https://github.com/matrix-org/matrix-spec-proposals/pull/4108) | Its code has two digits and ours twelve. Nothing is asked on a new device that scans, so the two QR codes are different texts and need different calls. |
| The new device shows a QR code with its key and a secret | WhatsApp and Signal | The secret opens nothing. It shows that the scanner saw the screen. |
| The user types a code on the new device | Matrix's check code in MSC4108, a proposal that is still open | Ours is longer, and made as in this SDK's approval. |
| A device a contact trusts can introduce another | WhatsApp, and Matrix cross-signing | Matrix keeps the user verified, because a separate master key vouches. Here the person stops being verified until the new device is checked. |
| Trust falls when a device appears | Wire, as for directory accounts | No difference. |
| Each device has its own identity key, and contacts must check it | [Sesame §6.1](https://signal.org/docs/specifications/sesame/) | No difference. |
| A removed device leaves the list at once | WhatsApp's primary signs a new list | WhatsApp's lists also expire after 35 days. These do not, because the first device may never come back. |

iMessage Contact Key Verification signs each device's keys with an account key that
[iCloud Keychain](https://security.apple.com/blog/imessage-contact-key-verification/)
syncs. Our rules forbid that for identity keys.

We found no shipped precedent for these:

- Statements merge without a server or an order. Research systems do this
  ([p2panda](https://docs.rs/p2panda-auth)). There too, a removal beats what the removed
  member did at the same time.
- A removal lists which of the removed device's links still stand.
- The first removal heard stands when two devices remove each other.
- The person's name is the first device's member id, also after that device is gone.

## Public API

```rust
Client::read_linked_devices(&mut self) -> Result<(), ClientError>        // once, stays on
Client::offer_link(&mut self) -> Result<LinkOffer, ClientError>          // new device
Client::enter_link_code(&mut self, code: &str) -> Result<(), ClientError> // where the QR code was
Client::scan_link(&mut self, scanned: &str) -> Result<(), ClientError>   // device the user has
Client::offer_link_as_existing(&mut self) -> Result<LinkOffer, ClientError> // device the user has, no camera
Client::scan_link_as_new(&mut self, scanned: &str) -> Result<(), ClientError> // new device
Client::confirm_link(&mut self, device: &MemberId) -> Result<(), ClientError> // same
Client::pending_link(&mut self) -> Result<Option<PendingLink>, ClientError>
Client::cancel_link(&mut self) -> Result<(), ClientError>
Client::linked_devices(&self) -> Result<Vec<LinkedDevice>, ClientError>
Client::unlink_device(&mut self, device: &MemberId, keep: &[MemberId])
    -> Result<Unlinked, ClientError>

LinkOffer { text: String, expires_at_ms: i64 }
PendingLink { device: Option<MemberId>, name: String, step: LinkStep, expires_at_ms: i64 }
enum LinkStep { Connecting, ShowCode(String), EnterCode, Confirm, Finishing }
LinkedDevice { device: MemberId, name: String, linked_by: Option<MemberId>, is_this_device: bool }
Unlinked { devices: Vec<MemberId>, still_in_groups: Vec<String>, not_told: Vec<MemberId> }
```

`confirm_link` takes the device that the prompt showed and fails before the user
typed the code. `device` is absent while nobody has scanned this one's code. There is
no new event, because a new case would break hosts that match every one. A host reads its
events as always, and then asks `pending_link` for the step. Once that is empty,
`linked_devices` says whether it worked.

## Formal models

`formal/linked_devices.pv` has every device's root key, the MLS chat as an authenticated
channel, and an attacker who is the network, any contact, and any device after its
removal. It covers:

- A contact takes a device into the person only if a current device's user confirmed it and
  the new device's user consented to that person.
- The network and contacts cannot add a device or remove one.
- Once a client has a removal, no later statement makes that device or one it linked
  afterwards current there.
- A directory's list and a linked person never share an id.

`formal/device_linking.pv` has the QR code, the notes, and the typed code, with an attacker who
has a photo of each QR code and reads each typed code. A new device agrees only to a
device of the person who holds it, and a person who scans only their own new devices links
only those.

`formal/device_linking_other_way.pv` has the same with the QR code on the device that the
person has.

Recorded gaps: a person who scans and confirms a stranger's code; a new device that scans
one; a device stolen while it is current can link and remove; a client that has
not heard of a removal, a fresh contact included, takes the removed device's word; and two
devices that remove each other can split contacts.

## Pull requests

1. `feat(core): devices that vouch for each other`. Statements, merging, commands, the
   model.
2. `feat(client): link devices without a directory`. The handshake, contacts, groups,
   end-to-end runs.
3. `feat(sdk): link devices without a directory`. Swift, Python, and the guide.
4. `feat(sdk): link devices when the one at hand cannot scan`.
