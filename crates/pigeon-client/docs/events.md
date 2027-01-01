# The event contract

Everything the client tells your app arrives as an event. Delivery is at least
once. Your app can see the same event more than once, and it never misses one.

## Record, then acknowledge

1. Call `next_event` (Swift: `nextEvent()`). It returns the oldest event that
   your app has not acknowledged, or nothing.
2. Store the event durably in your own store (skip this for messages if the
   [client keeps history](history.md)), keyed by its `id`. If the store
   already has that `id`, skip the write.
3. Call `ack` with the event's `id`.

Until you call `ack`, `next_event` returns the same event with the same `id`.
That stays true after a crash and after the client is reopened from its vault.
Only after `ack` does the client send the sender's delivery receipt and let the
core forget the event. An `ack` of an `id` that is not pending does nothing, so a
second `ack` is harmless, also after the client was reopened. Pass the event's
`id`, not its `message_id`: `ack` cannot tell a wrong id from an old one, and the
event then comes back.

If your app acknowledges an event before it is stored, a crash between the two
loses the event. The core has forgotten it, and the sender has a receipt for
it.
If your app stores without deduplicating, a crash between the store and the
`ack` shows the event twice.

In Swift, `drainEvents` runs these steps for every pending event. It stops at
the first event that your `record` closure throws on, and leaves that event
pending.

## When to look for events

Listen for updates with `Updates::listen` (Swift: `client.updates`, Python:
`pigeon.updates(client)`). A listener gets `EventsReady` (Swift:
`.eventsReady`) when events may be waiting. Drain the events each time. The
first update of every listener is `EventsReady`, for events that were pending
before it started, so you need no separate first drain.

You can have several listeners. Each gets every update. A listener ends when its
task is cancelled or the client is closed. Several `EventsReady` that nobody has
read yet count as one, and a listener that is not read keeps only the newest 256
status lines.

`Status` (Swift: `.status`) updates are lines about relay connectivity, for
logs and diagnostics. They are not events and need no acknowledgement.

## Ids

Member, group, and request ids are lowercase hex. An event's `id` is an opaque
string. Use it only for deduplication and `ack`.

## Events

| Rust `EventBody` | Swift `EventBody` | Meaning |
| --- | --- | --- |
| `Message { from, message_id, text, request, sent_at_ms, reply_quote, attachments, link_preview }` | `.message` | A text from a contact. `request` is true when the sender is not a contact yet and the text is a message request. `text` is empty only when `attachments` is not. `link_preview` is the sender's preview of a link in the text, if any. See [replies](#replies-reactions-and-notices) for `sent_at_ms` and `reply_quote`. |
| `Sent { message_id }` | `.sent` | A relay stored one of your outbound items. For a text, `message_id` is the id that `send_text`, `send_message`, `send_group_text`, or `send_group_message` returned. Other items, such as key material and receipts, have ids that your app has never seen. Acknowledge those without recording anything. |
| `Delivered { to, message_id }` | `.delivered` | The recipient's client recorded your message, or your acceptance of their request. `message_id` is always an id that a call returned to you. |
| `Accepted { by, acceptance_id }` | `.accepted` | A contact accepted your message request. |
| `MessageEdited { from, edit_id, message_id, text }` | `.messageEdited` | A contact replaced the text of their message `message_id`. Apply it only after the [check](#edits-and-deletes). |
| `MessageDeleted { from, deletion_id, message_id }` | `.messageDeleted` | A contact deleted their message `message_id` for everyone. Apply it only after the check. |
| `Read { by, receipt_id, message_ids }` | `.read` | A contact displayed these messages you sent them. |
| `Typing { from, typing }` | `.typing` | A contact started or stopped typing. Show it for at most 15 seconds after the last one. Acknowledge it like any event, but never record it as history. |
| `GroupCreated { group_id, name, owner }` | `.groupCreated` | This device is in a new group, because it created the group or another member added it. |
| `GroupMessage { group_id, from, message_id, text, reply_to, attachments, link_preview }` | `.groupMessage` | A text in a group from another member, or from the user on another device, with the id of the message it answers, its attachments, and the sender's link preview, if any. Texts this device sent are not reported back. |
| `GroupDelivered { group_id, message_id, delivered, intended }` | `.groupDelivered` | `delivered` of the `intended` other members have your group text `message_id`. Each event counts everyone so far, so keep the newest. A person with several devices counts once. Members send these receipts in batches, at least 2 seconds after they record a message and later in a large group. |
| `GroupMessageEdited { group_id, from, edit_id, message_id, text }` | `.groupMessageEdited` | Another member replaced the text of their group message. Apply it only after the check. |
| `GroupMessageDeleted { group_id, from, deletion_id, message_id }` | `.groupMessageDeleted` | Another member deleted their group message for everyone. Apply it only after the check. |
| `GroupRead { group_id, by, message_ids }` | `.groupRead` | Member `by` displayed these group messages, all of them yours. Count distinct [authors](#who-did-something-in-a-group) to show "Read by N". When `by.is_me`, the user read them on another device, so clear their unread marks and count nobody. |
| `GroupTyping { group_id, from, typing }` | `.groupTyping` | Another member started or stopped typing in the group. Acknowledge it without recording it. |
| `GroupReaction { group_id, from, message_id, reaction }` | `.groupReaction` | Another member's reaction to the group message `message_id` is now `reaction`, or gone when that is empty. |
| `GroupChanged { group_id, by, person_id, change }` | `.groupChanged` | The group's coordinator ordered a change made by member `by`. Your own changes arrive here too, once they land. `change` is a member added, removed, or left, an admin promoted or demoted, a rename, a new group relay, or the group dissolved. `person_id` names the person whose membership or role changed, if the group's members are persons. |
| `GroupInviteeNotAdded { group_id, member, reason }` | `.groupInviteeNotAdded` | The core could not add someone: an invitee left over from creating a large group, or a person whose app can't read a group that holds people. `reason` is for the creator to read. |
| `GroupSecurityWarning { group_id, code, evidence }` | `.groupSecurityWarning` | The group's order of changes has a problem. Code 1 is a coordinator fork, and code 2 is a rejected coordinator entry. Code 3 means that this device can't follow the group, because the relay no longer has the change that comes next after it joined, or because too many invitations back into groups were waiting for device lists. Name the group, and tell the user to ask its owner to update, then remove them and add them again. Code 4 means that a message by a device that is no longer in the group came through a mailbox the group left. The client does not show it. The device was lost or removed, so tell the user. Code 5 means that such a device closed that mailbox to the others, so messages in it that this device had not read are lost. Tell the user. Show it prominently. |
| `Reaction { from, message_id, reaction }` | `.reaction` | The contact's reaction to `message_id` is now `reaction`, or gone when that is empty. Either of you may have sent that message. |
| `ScreenshotNotice { from, message_id }` | `.screenshotNotice` | The contact's app says they took a screenshot of the chat. `message_id` is the notice's own id. |
| `EphemeralChanged { by, enabled }` | `.ephemeralChanged` | The contact turned the ephemeral chat on or off for both of you. While it is on, keep the chat's messages in memory only. |
| `RelayRecommendation { from, message_id, relay_urls }` | `.relayRecommendation` | The contact suggests these relays. Add one only when the user asks. |
| `ContactRelaysChanged { contact, relay_urls }` | `.contactRelaysChanged` | The contact reads these relays now. The client already sends there, so you may ignore this. |
| `DirectoryKeyChanged { directory, account, previous, current }` | `.directoryKeyChanged` | Your key directory now maps an account to a different identity. See [trust levels](trust.md#when-a-directory-changes-a-key). |
| `Person(event)` | `.person` | Something about a person who uses several devices. See [below](#people-with-several-devices). |

`from`, `to`, `by`, `previous`, and `current` in the 1:1 events are each a
`ContactRef`. A `ContactRef` holds the contact's member id, the name that
the client knew when it read the event, and a `conversation_id`. File the chat
under the `conversation_id`. It is the member id, or the person's id once the
contact has proved their account. Show a contact's name where your app has one.

Text, quotes, and reactions come from another
user. So do an attachment's file name, type, dimensions, and thumbnail. Treat it as untrusted input in your interface.

A blocked member's `GroupMessage` and `GroupReaction` events still arrive,
because every member must process a group's messages to stay in it. Check
`Client::is_blocked(from.member_id)` when you
show one, and collapse it behind "Message
from a blocked person" with a way to reveal it. Check again each time you show
it, so unblocking reveals it
([ADR 0015](../adr/0015-blocking-reaches-into-groups.md)). The core refuses a
Welcome from a blocked admin, so a blocked person cannot add you to a group.

## Who did something in a group

`from` in the group events, and `by` in `GroupRead`, are each a `MemberRef`:

- `member_id` is the device that did it.
- `person_id` is the person the device belongs to. It is empty in a group whose
  members are devices, such as any group with a user of the Pigeon app. It is also
  empty until the client holds a device list that names all of the person's devices
  in the group.
- `is_me` says that the user did it, on another of their devices. Record it as
  the user's own.

Show and count people by `person_id`, or by `member_id` when there is none. In Rust,
`author()` returns that. Keep it with each message as its sender, because the
[check](#edits-and-deletes) for an edit compares it: any device of a person can
change what another of theirs sent. In `GroupCreated` and `GroupChanged`, `owner` and
`by` are plain member ids.

## People with several devices

These arrive only when your app [gives the client device lists](directory.md), or when
someone [linked their devices](linked-devices.md).
Each is a `PersonEvent` inside `EventBody::Person`.

| `PersonEvent` | What to do |
| --- | --- |
| `ConversationRenamed { from, to }` | A contact proved their account. Move what you hold under `from` to `to`, and add it to what is there. |
| `DevicesChanged { account, conversation_id, change }` | Show in the chat which devices were added, removed, or rejected. The account can be the user's own. |
| `DirectoryConflict { account, version, quoted_by }` | Your directory signed two different lists with one version. Show it prominently. |
| `DeviceListWanted { account }` | Fetch the account's list and apply it. Messages go to the devices already known meanwhile. |
| `DeviceMissedMessages { to }` | Too much waited for the device `to`, so its oldest messages were dropped. The person's other devices have queues of their own. You get this once until the device has been told. |
| `MessagesMissed { from, count }` | This device will never get `count` messages from the device `from`. Show the gap in the chat. |
| `GroupDeviceChanged { group_id, person_id, device, change, by }` | Show in the group that a device of this person joined, was removed, or was rejected. The person can be the user. |
| `GroupHeld { group_id, account, signer }` | The group waits. See [a group that waits](trust.md#when-a-group-waits-at-a-directory-key). |
| `GroupDeviceNotAdded { group_id, person_id, device }` | The group is full, so this device stays out of it. |
| `HistoryApprovalWanted { device }` | A new device of the user asks for old messages. [Show the prompt](history.md#what-the-prompt-must-say) from `pending_approvals`. |
| `HistoryApprovalClosed { device }` | Take that prompt down, or read its `status` again. |
| `HistoryCodeReady { device }` | On the new device: show the codes from `history_codes`. |
| `HistoryTransferred(transfer)` | Show how many old messages were sent to or taken from another device. |
| `OwnDevice { device, conversation_id, action }` | The user did this on another of their devices. Record it as their own. |

`OwnAction` is a message, an edit, a delete, a reaction, a read mark, a notice, or a
decision about a contact. The client has already followed a decision, such as a
block. `Read` clears the unread mark here. Copies reach the user's other devices up
to 30 seconds late, so that a relay cannot easily tell that they belong to the
message sent at the same time. When your app goes to the background, ask the system for
time to run until `has_copies_to_send` is false.

`Delivered` also arrives for messages that another of the user's devices sent. If you
do not hold the `message_id` yet, keep the event until you do, or ignore it.

`Sent` arrives once for a message, when a relay stored it for the first of the
person's devices.

## Send once, even across a crash

Your app records what it sends, because no event reports it back. If the app
stops between the call and its own write, it cannot know whether the message
went out. Choose the id yourself to close that gap:

1. Make a UUID, for example with `new_uuid` (Swift: `newMessageId()`).
2. Store the text under that id, marked as not sent yet.
3. Pass the id to `send_message`, `edit_text`, or their group versions.
4. Mark it as sent when the call returns.

At the next start, call again with the same id for everything still marked as not
sent. The client queues it once, and ignores the text of the later call. This
holds for recent sends (the core remembers its last 1,024 commands), so retry
when your app starts, not days later.

The letter case of the id does not matter for this, so a UUID that Swift wrote in
uppercase and your database stored in lowercase is still one message. Events name
the id as your first call wrote it. Compare UUIDs without regard to case.

For a 1:1 message or an edit, the id you pass is the message or edit id. A
group message gets its own id from the core. `send_group_message` returns it,
also when you call again with your id, and its events name the core's id. So
store both.

A call that fails with a storage error may still have taken effect. Call again
with the same id.

## Edits and deletes

The client keeps no history unless you [turn it on](history.md), so it cannot tell whether an edit or a delete is
allowed. Your app decides, with `change::check` (Swift:
`checkMessageChange`, with member ids as bytes), against the original it
recorded ([ADR 0014](../adr/0014-message-changes-and-presence-ride-in-mls.md)):

- Pass the event's `from` as the changer. It is the sender that MLS
  authenticated. Nothing inside an edit or a delete names its author, and text
  that looks like a member id is only text.
- In a chat whose `conversation_id` is a person's id, any device of that person may
  change what another sent. Pass the `conversation_id` as both the original's
  sender and the changer. For a change in `OwnDevice`, look only among the user's
  own messages. If the original is in another chat, ignore the change.
- Only the original's sender may change it: edits for 15 minutes and deletes
  for 24 hours, counted on your clock from when your app recorded the
  original. For your own message, the original's sender is your member id and
  the time is when you sent it.
- A deleted message can't be edited or deleted again, and an edit to empty
  text is refused unless the message has attachments. Pass `deleted`,
  `has_attachments`, and whether the new text is empty, so the check can
  apply these rules. `edit_text` itself accepts empty text, because only your
  app knows whether the message has attachments. Run the check first.
- Ignore a change the check refuses, and one whose original you do not hold.
- Keep at most 20 earlier versions of an edited message. A deleted message
  shows "This message was deleted" and keeps no text, versions, attachments,
  or reactions.

Use the same check before you offer Edit or Delete for Everyone on your own
messages. Send them with `edit_text` and `delete_for_everyone`, which return
the edit's or the deletion's id, or with `edit_group_text` and
`delete_group_message_for_everyone`. Send read receipts with `mark_read`,
which takes message ids, or `mark_group_read`, which takes each message's
sender and id and leaves out messages from a blocked member or someone no
longer in the group, and typing with `set_typing` and `set_group_typing`. Typing is
sent only on a relay connection open at that moment, and only to a relay that
speaks the newer protocols. Otherwise it is dropped. In a 1:1 chat, the first
signal usually finds no connection to the contact's relay and only opens one, so
repeat it every few seconds while the user types. The connection closes two
minutes after the last signal. None of these events
owes a delivery receipt, and none should raise a notification.

In Swift, `checkMessageChange(change:original:changer:nowMs:)` returns a
`MessageChangeVerdict`: `.allowed`, `.notOriginalSender`, `.windowClosed`,
`.alreadyDeleted`, or `.emptyText`. `messageChangeLimits()` returns the
windows and the version limit.

## Replies, reactions, and notices

`send_message` and `send_group_message` take what a message answers. A 1:1
reply carries a quote, cut to one line of 80 characters, and the other side
shows it as it is. A group reply carries the `message_id` it answers, and each
member looks that message up in its own history.

`sent_at_ms` in `Message` is the sender's clock, never later than yours. Order a
chat by when you recorded each message, and use `sent_at_ms` to show that one
was delayed. A group message has no sender time.

Send reactions with `send_reaction` and `send_group_reaction`. Each person has
one reaction per message, so a new one replaces the last. Record your own
yourself. `send_screenshot_notice`, `set_ephemeral`, and `recommend_relays` need an accepted
contact. The Pigeon app shows and sends all of these, so users of your app and
of Pigeon can use them together.

An ephemeral chat is a promise between the two apps, not something the other
device enforces. After it ends, pass no quote of a message from that time: both
sides would keep it. A quote is only text, so the side that receives one can't
tell where it came from. To send a message again that was written in that time,
or whose file finished uploading later, use `resend`, without the
quote. This device's history does not record it. For a contact with an account or linked
devices, a copy also goes to the user's own other devices, and theirs does.

## Link previews

A `LinkPreview` has a `url`, `title`, `site_name`, and `description`. The
sender's app built it and sent it inside the encrypted message
([ADR 0013](../adr/0013-the-sender-builds-link-previews.md)). The core has
checked that `url` is an http or https link the text shows. The client never
fetches the link, and your app must not either: fetching on receipt tells the
site, and a sender who runs it, who got the link and when. Show the preview as
it is, next to the URL's real host, because the sender chose the title and
description.

To send one, build it from a link in the user's own text and pass it to
`send_message`. Fetch the page before sending, without cookies, and only when
the user has previews turned on: the site sees the sender's address. A preview
whose URL the text does not show is refused.
