# Groups that know linked people

Issue #263, unit D12. Decision record:
[ADR 0024](../adr/0024-a-group-holds-linked-people-and-an-old-one-is-replaced.md). It builds on
[Link devices without a directory](linked-devices.md) and on the version 5 groups in
[Several devices per person](multi-device.md#groups).

Version 4 groups hold devices. A linked person's phone and tablet are two members there, and
two gaps follow. A lost phone that owns a group can't be taken out and reads on. A plain
member's new tablet waits until a person who is an admin adds it. **Policy version 6** closes
both. Each linked person is one member with several devices.

## What a user sees

| Before | With version 6 |
| --- | --- |
| Alice loses the phone that owns the group. It stays and reads. | Alice removes the phone on her tablet. It leaves every such group, and the tablet goes on as the owner. |
| Bob, a plain member, links a tablet. An admin must add it. | The tablet comes in by itself once an admin's app is online. Nobody taps anything. |
| Alice's phone and tablet are two members. | Alice is one member. |

An existing group stays as it is until its owner agrees to upgrade it. The app then makes a new
group with the same name and people, and closes the old one.

## The group

**Version 6 is version 5 with another kind of evidence.** Roles belong to persons, an admin's
device commits each change, every member checks the evidence, and the relay's permanent
controller is nobody's key. Only what proves a person's devices differs:

| | Version 5 | Version 6 |
| --- | --- | --- |
| Who says which devices are a person's | A directory, in a signed list | The person's own devices, in a signed statement |
| Newer wins | By version number | Statements merge. A removal is final. |
| A member can't check it | The group waits for the host to pin a key | Never. The statement holds every key that is needed. |
| MLS extension | `0xf003` | `0xf005` |

A group is made as version 6 only if its creator called `read_linked_devices`, has no
directory account, and every member's join material says that their app reads version 6.
Otherwise it is version 4, as before.

### Data shapes

```proto
// What a device says of its person's devices, in a form others can pass on.
message SignedLinkedDevices {
  LinkedDevices devices = 1;  // without contact cards
  bytes said_by = 2;          // member id of a device that it counts
  bytes signature = 3;        // by said_by
}
// In GroupPerson, for a linked person. Every member computes it.
message GroupLinkedDevices {
  bytes first_member_id = 1;
  repeated GroupDeviceLink links = 2;    // member_id, linked_by
  repeated RemovedDevice removed = 3;
  repeated bytes former_ids = 4;         // rule 6
  repeated bytes moved_ids = 5;          // leaves older than their device's link
}
```

```text
signature: "pigeon.linked-devices.word.v1" || said_by || digest of the statement
```

The digest is the one that contacts compare already. It names the first device, each link, and
each removal with the links it keeps. It leaves out contact cards, so a group's members do not
learn the relays of a device that they have no chat with.

**This changes one decision of ADR 0023.** There, a statement had no signature of its own,
because the 1:1 chat proves who sent it. A group commit is made by an admin, so a removal in
it needs proof that a device of the person said so. Without that, any admin could take any
device out of a person. The price is that a contact can show others what a device
said about its person. Links could be shown before, because both ends sign them.

A person who has linked nothing is their one device, with no statement. When the first other
device is linked, the group renames them to the linked person. A contact's chat does the same.

### Rules every member checks

`SyncDevices` carries one signed statement.

1. Each link in it has both signatures, and `said_by` signed the statement.
2. `said_by` is current in what the group holds, or standing links in the statement lead to it
   from there. This is the rule for 1:1 chats.
3. The group merges the statement with what it holds. A removed device never becomes current.
4. Leaves of devices that are not current go, in the same commit. A device that comes in must be
   current, and its leaf must not name another person.
5. A device that is in the group on its own joins a linked person only by a statement that *it*
   signed, or because it is that person's first device, whose id is the person. It brings its
   role along. The consent of another device isn't enough, because it may have cancelled that.
6. A removed device can't be added again, also not as a person of its own, by an invite link for
   example. This holds for the first device and for each one whose link the group was shown. A
   bare claim that a device was removed shuts nobody out, or a person could bar a stranger.

**What the group stores** for a linked person is the first device's id, each link without its
signatures, each removal with the links it keeps, and the ids that rule 6 bars. A leaf that is
older than its device's link names no person, so the group also lists those devices. With the most
links and removals that a statement may hold, this is about 20 KB in the group's context.

**The group's order settles two devices that remove each other.** The relay's coordinator puts
commits in one order. The first removal counts, and the other device's word is refused from
then on. In 1:1 chats each contact may have heard another one first. So a group and
a contact can disagree about which device is Alice's, and the app shows the group's members as
the group has them.

### Removing the owner's device

| Who is left in the group | What happens |
| --- | --- |
| Another device of the owner's | It commits the removal. It is the owner now. |
| Another admin, or their device | Their app commits it, once it hears from the owner's other device in a 1:1 chat or in the group. |
| No admin's device | Any member's app takes the lost devices out and moves the group to a new mailbox, as in [version 5](multi-device.md#when-no-admin-has-a-device-left). Each admin person's statement must remove every device that they have in the group. The next device of the owner comes in as the owner. |
| No member who knows another device of the owner's | Nothing, until one hears of it. The owner's other device tells every contact. |

After the commit, the removed device has no key for later messages, and the relay takes and gives
it nothing. It can't commit, and rule 6 keeps its key out. It keeps what it had read.

**An invite link is a way in for anyone who has it.** A thief who saw one can ask to join with a
new identity, as any stranger can. The app should tell the user to revoke links after a loss.

### A new device

The new device needs a leaf, so an admin's app must commit, and the relay takes the new set of
capabilities only from an admin's key. Three steps happen without a person:

1. Another device of the user's, or any member with a chat to the new one, asks it for a
   KeyPackage.
2. It sends that and the signed statement to the admins, inside the group.
3. The first admin's app that is online commits both.

**It waits for an admin's app, never for an admin's decision.** To drop that wait too, the relay
would have to take capabilities from every member, and then any member could shut the others
out. That is a change to the relay and to who is trusted, so it isn't made here.

### Whom a member's app shows as one person

Someone who joins gets the group's state from the admin who added them. Until they have seen a
signed statement, only that admin says that two devices are Alice's. So each person with
several devices has one of them send its statement to the group when another person's device
joins, and when it joins itself. An app
shows a person as confirmed when the user knows them as a contact with these devices, or when
it has checked such a statement. Until then events name the device and no person.

The cost is about 14 KB for each person with two devices, once for each time people are added.

## Upgrading a version 4 group

**A version 4 group can't be changed in place.** The relay fixes its permanent controller, the
owner's device, at registration. MLS lets a group require an extension only when every leaf
supports it ([RFC 9420 §7.2](https://www.rfc-editor.org/rfc/rfc9420.html#section-7.2)), and a leaf
says so only when it joins. MLS's own answer is a new group with the same members
([§11.2](https://www.rfc-editor.org/rfc/rfc9420.html#section-11.2)).

```text
owner's app                                        every member's app
                    <-- each message says "I read version 6" --
group_upgrade: whom it still waits for
upgrade_group: the user agrees
                    -- offer: id of the new group -->
                                                   checks that it is the owner
                    <-- KeyPackage, own statement --
has all of them: makes the new group
the old group takes no more messages
                    -- "upgraded": the id and
                       where the Welcome is ------>
                                                   the old group takes no more messages
                                                   joins the new group
```

**Who can read it.** A message from an app that reads version 6 and turned linked devices on
says so in a field that older apps skip. Delivery receipts carry it too, so a group that is in
use tells the owner's app without anybody writing. An app sends an offer, an answer, or the
end of an upgrade only while it knows that everyone in the group can read it. So a released app meets
no message that it can't read, and shows no warning, also if someone adds it during an upgrade. One gap
is left: whoever an admin adds in the moment between the last answer and "upgraded" stays in the
closed group, and an admin has to add them to the new one.

**The new group is made only when every member's app has answered with a KeyPackage.** That
KeyPackage names extension `0xf005`, which is the proof: MLS refuses a leaf without it. One member
with an older app keeps the old group as it is, for as long as they have it. `group_upgrade` names
these members, and the owner can ask them to update, or remove them. Nobody is left behind by a
timer. When a member's own devices change, their app answers again, and when a KeyPackage expires
after 84 days, the owner's app asks again. Where two answers don't fit together, neither counts, so
the owner sees both names: a device that another one names as its person's says it is alone, or two
devices removed each other. A device that was removed from its person doesn't answer. An offer that a
member's app ignored is not repeated. The owner cancels and starts again.

**Who may upgrade it.** The owner's device, or another device of the owner's that is in the group
too. An owner's device that is linked shows its signed statement too, so members learn whom its
person removed. For the second, the offer holds the proof: that device's signed statement, with the
owner's device as the person's first one. If another device was first, the offer also holds what the
owner's device itself last signed about its person, which names the same first device. The
signed consent to a link would not do, because a user can cancel after a device signed it. A
member's app ignores any other offer. A plain admin can't upgrade the group.

**What each member's app checks.** The offer came through the old group from someone who may
upgrade it. The Welcome's group has the id in the offer, and the device that made the offer
founded it and added the member. If that Welcome was lost, an admin of the old group can add the
member again, once "upgraded" told the member of the new group. The Welcome alone doesn't show who
is an admin. `group_upgrade` gives the people who are in only one of the
two groups, so the app can show that.

**What stays and what does not:**

| | |
| --- | --- |
| Name, relay, people, admins | The same. Two linked devices that were two members become one person. |
| History | Stays in the old group's chat. The new chat starts empty. Nothing is copied. |
| Messages on their way | A message that was sent to the old group before the sender heard still arrives there. |
| Verification | It belongs to devices, so nobody whom the user verified loses it. The group is new: its members checked the offer and not each other, so an app that shows a group as verified starts over. |
| Invite links | The old ones stop. The owner makes new ones. |
| Removed devices | Not taken along, if the owner's app heard of the removal. |

**The old group is closed and not deleted.** From "upgraded" on, each member's app refuses to send
there and names the new group. The app keeps showing the old chat. The relay drops the
mailbox after 30 days without use.

**Members see it.** An app gets `GroupJoined` for the new group, and `group_upgrade` links the two.
There is no new event, because apps on SDK 3.0.0 match every event. The guide tells apps to show
a line in both chats: "Alice upgraded this group so that everyone's devices work in it."

**Only one upgrade wins.** If two devices of the owner's start at once, the one with the lower
member id goes on, and the other answers it. Neither can finish without the other's answer. If the
one that started was lost, the other one's offer says that it was removed, and members follow that
offer instead. The first such word that a member's app follows stands, and it ignores what the removed
device offers after that. A member who answers another offer is waited for again, so an app that
has its old answer makes no group that leaves them behind.

**The owner can cancel** until the new group is made.

### When the owner's device is lost already

| The owner has | Result |
| --- | --- |
| Another linked device in the group | It upgrades the group, and leaves the lost one behind. The lost device can still read what is sent to the old group by a member who has not heard yet. |
| Another linked device that is not in the group | Nobody can add it as the owner. Members make a new group by hand. |
| No other device | The same. Nobody can speak for the owner. An app can offer to make a new group with the same people, which is what users do today. |

A version 4 group makes each own device an admin when it is linked, so the first row is the usual
case for someone who linked a device before the loss.

## What an attacker can do

The attacker runs the relay, is any member, an admin, or holds a device of a member's before or
after its removal.

| Attacker | Can | Cannot |
| --- | --- | --- |
| Removed device | Keep what it read. Read messages in the old mailbox until the removal is committed. Ask to join by an invite link as a stranger. | Read or write later, commit, come back with its key, or undo its removal. |
| Stolen, not removed yet | What its person can: link a device, remove the others, and use the owner's role. The first commit wins. | Hide it. Each change shows in the group. |
| Admin | Remove people, add people, and delay a device change by not committing it. | Add a device to a person, take one device out of a person, or keep a removed owner's device in when another admin's app is online. |
| Plain member | Send any person's statement to the admins. | Make one up. Upgrade the group. While no admin's device is in, shut others out of the mailbox, as in version 5. |
| Stolen device of the owner's person, in a version 4 group | Offer an upgrade, also once it was removed. Members who know that ignore the offer. The others follow it, as they follow the owner today, and see it. So does one who answered and heard of the removal only then, because their app can't tell this from an honest upgrade whose device was lost later. With a changed app it can leave people out. | Finish an upgrade with an unmodified app while the user's other device is in the group, because that one doesn't answer. |
| Relay | Delay or drop commits, offers, and statements. See that a second group with as many members starts. | Read, forge, or reorder what is signed. Say that a member's app is newer than it is. |

Two limits are the same as in version 5. The group forgets a person who is removed, with their
removed devices, so an admin who adds them again must hold the newer statement. And a plain
member's lost device stays until an admin's app is online.

Three are new. A member of two groups can offer, in one that they own, the id of a new group that they
know from the other. Members of the group that really became the new one are not affected. Someone
else who took that offer can't be added to the new group until they leave the group with the offer.
If a changed app on a removed device answers an upgrade as someone on their own, and the owner's app
has not heard of the removal, it comes along as a separate person, whom an admin can remove. And a
device that was in a version 6 group on its own, was linked by another one, and is lost before its
app ran again, stays there as a person of its own. An admin can remove it. If it owns the group,
nobody can. The guide says to keep the device open until linking ends.

## What each choice follows

Each source was read on 24 December 2026.

| Choice | Follows | Differs, and why |
| --- | --- | --- |
| One leaf for each device, and the app groups them | [RFC 9750 §6.7](https://www.rfc-editor.org/rfc/rfc9750.html#section-6.7), Wire, WhatsApp | No difference. |
| Not one shared leaf for a person | [MLS virtual clients](https://datatracker.ietf.org/doc/html/draft-ietf-mls-virtual-clients) describe it. There "compromise of a single emulator client" is compromise of the whole virtual client, and a removed one reads on until the others rotate each group. | Hides how many devices a person has. We give that up, because taking out a stolen device is the point. |
| Removing a device changes the group's key at once | WhatsApp clears every sender key when a member leaves ([paper](https://www.whatsapp.com/security/WhatsApp-Security-Whitepaper.pdf), version 10) | WhatsApp's primary phone signs the new device list. Here any current device does. |
| A new group with the same people | [RFC 9420 §11.2](https://www.rfc-editor.org/rfc/rfc9420.html#section-11.2), [Matrix room upgrades](https://spec.matrix.org/latest/client-server-api/#room-upgrades), [Telegram's supergroups](https://core.telegram.org/api/channel) | MLS links the two groups with a pre-shared key and a `ReInit` commit. A released app would refuse that commit in a version 4 group, so an offer inside the old group links them. The new group's secrets do not depend on the old one's. |
| The old group closes and points to the new one | Matrix's `m.room.tombstone`, Telegram's `migrated_to` | Matrix lets members join by themselves. Here they are added, as in Telegram. |
| It waits until every client is ready | [Wire's move from Proteus to MLS](https://docs.wire.com/latest/understand/team-feature-settings.html) counts users and clients that can follow | Wire can also set a date after which it moves anyway. We don't, because that cuts people off. |
| The one who starts it also finishes it | [RFC 9750 §5.2](https://www.rfc-editor.org/rfc/rfc9750.html) warns that several members who finish a reinitialization can fork a group | There, another member may take over. Here only the owner's devices may, and one of them wins by its id. |

We found no shipped precedent for these:

- A group merges what a person's devices say, with no server that orders it. The group's commits
  do that.
- A device that was a member on its own brings its role to the linked person.
- The owner's other device upgrades a group with what the lost device last signed as proof.
- Members answer an offer with a KeyPackage before the new group exists.

## Public API

```rust
Client::group_upgrade(&self, group_id: &str) -> Result<GroupUpgrade, ClientError>
Client::upgrade_group(&mut self, group_id: &str, coordinator: SigningPublicKey) -> Result<(), ClientError>
Client::cancel_group_upgrade(&mut self, group_id: &str) -> Result<(), ClientError>

GroupUpgrade {
    step: GroupUpgradeStep,
    waiting_for: Vec<String>,        // member ids whose app is too old or has not answered
    other_group: Option<String>,     // the new group's id, or in the new group the old one's
    only_here: Vec<String>,          // member ids in this group and not in the other one
    can_cancel: bool,                // this device started it
}
enum GroupUpgradeStep { NotNeeded, NotAllowed, Ready, Started, Upgraded }
```

`Group::persons`, `GroupDeviceChanged`, and `GroupDeviceNotAdded` serve version 6 as they do
version 5. Nothing of SDK 3.0.0 changes its shape.

## Formal models

- `formal/linked_groups.pv`: a device enters a person of the group only if a current device linked it
  and it agreed; a device leaves a person only by the word of one that the group counts; a
  removed device's word changes nothing; a removed device learns no later message.
- `formal/group_upgrade.pv`: a member joins a new group only by an offer from the owner's person; the new
  group is made only with those who can read it; nobody whom the owner's app left out learns
  its messages.

## Pull requests

1. `docs(design): groups that know linked people`
2. `feat(core): linked devices sign what they say`
3. `feat(core): groups of linked people`, with `linked_groups.pv` and end-to-end runs
4. `feat(core): upgrade a group to a new one`, with `group_upgrade.pv`
5. `feat(client): upgrade a group`, with an end-to-end run
6. `feat(sdk): upgrade groups from Swift and Python`, with the guide
