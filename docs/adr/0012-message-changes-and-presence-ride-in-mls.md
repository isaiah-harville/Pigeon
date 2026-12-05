# 0012. Edits, deletes, read receipts, and typing ride in MLS

- Status: Accepted
- Date: 2026-12-05

## Context

People expect four things from a chat app that Pigeon lacks (issue #278):
read receipts, typing indicators, deleting a message for everyone, and editing
a sent message. Each must work in 1:1 chats and in groups.

Each one changes or describes a message another device already holds, so each
is a claim that someone has to be allowed to make. A forged edit or delete
rewrites history on another person's phone. The relay is not trusted for
authentication (`AGENTS.md`), and a sender's clock is not trusted either.

Two existing behaviors get in the way. Every stored mailbox or group entry
makes the official relay send a visible, content-free "New message" push, and
every MLS application message is kept by the relay for up to 30 days. A typing
indicator is worthless after a few seconds, and a push for a read receipt is
noise.

Message history belongs to the host ([ADR 0006](0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)),
so the core cannot check an edit against the original on its own.

## Decision

Each feature is an MLS application message in the chat it concerns, so MLS
authenticates its sender like any text.

**Wire.** `DirectApplication` gains `DirectEdit`, `DirectDeletion`,
`DirectReadReceipt`, and `DirectTyping`. `GroupApplicationContent` gains
`GroupEdit`, `GroupDeletion`, `GroupReadReceipt`, and `GroupTyping`. The core
reports group ones as `GroupMessageEdited`, `GroupMessageDeleted`,
`GroupMessagesRead`, and `GroupTypingChanged`; 1:1 ones arrive in
`DirectApplicationReceived` as before. Hosts send group ones with
`SendGroupEdit`, `SendGroupDeletion`, `SendGroupReadReceipts`, and
`SendGroupTyping`.

**Who may edit or delete.** Only the original sender, checked by the
recipient: the authenticated sender of the edit or delete must be the
authenticated sender of the original. Edits are allowed for 15 minutes and
deletes for 24 hours, measured on the recipient's clock from when it received
the original. An edit, delete, or read receipt whose target the recipient does
not hold, whose sender does not match, or whose window has closed is refused and
ignored; it never reaches history. One pure function in `pigeon-core`,
`check_message_change`, decides this for every host, and `pigeon-ffi` exposes it
to Swift.

**Edits.** An edit carries the full new text and nothing else: attachments and
their pointers never change, so an edit only changes a caption. A sender may
edit any number of times in the window. Recipients show the latest text with an
"Edited" label; tapping it shows the earlier versions above the current text,
as Apple's Messages does. Each device keeps at most 20 earlier versions of a
message and drops the oldest past that.

**Deletes.** Recipients replace the message with "This message was deleted"
and drop its text, earlier versions, attachment pointers, and reactions from
their store. Reactions that arrive later for it are ignored.

**Read receipts.** On by default, with a toggle in each chat's settings, 1:1
and group. The toggle is reciprocal per chat: turned off, the device neither
sends read receipts in that chat nor shows the ones it receives. A host sends
one receipt for all messages it displayed since the last one, at most 128 ids,
and at most once every 2 seconds per chat, the same batching that keeps group
delivery receipts from growing the mailbox by one entry per member per message.
The core reports a group receipt only for the reader's messages that this
device sent. A group shows "Read by N", counting distinct readers.

**Typing.** Always on, with no setting. A host sends "typing" at most once every
10 seconds while the person types in an open chat, and "stopped" after 5 seconds
without a keystroke, on send, or on leaving the chat. A recipient hides the
indicator 15 seconds after the last "typing", by its own clock. A host never
sends typing to a blocked contact, in a group with a member it blocked, in a
message request, or in a chat that is not on screen.

**How they travel.** `OutboundItem.delivery` tells the host what the relay may
do with an item:

| Delivery | Relay stores it | Relay may push |
| --- | --- | --- |
| `UNSPECIFIED` (texts and everything else) | yes | yes |
| `QUIET` (edits, deletes, read receipts) | yes | no |
| `LIVE` (typing) | no | no |

Mailbox protocol 6 adds a `delivery` field to `publish`: `quiet` stores the
entry without a push, and `live` hands it to the recipient's open connections
as a `signal` frame and stores nothing. Group relay protocol 10 adds `quiet` to
`append` and a `signal` frame that reaches the group's other open connections
and is never stored. The relay answers a `live` publish the same way whether or
not anyone was connected, so it is not a presence oracle for the sender. A
nearby link carries every kind as it does today. A host whose relay speaks only
the older protocol deposits `QUIET` items as ordinary entries and drops `LIVE`
ones.

**Notifications.** None of the four makes the app show a notification.

## Alternatives considered

- **Unauthenticated side channel for typing and receipts** (a relay frame
  outside MLS): cheaper, but the relay or anyone who knows a mailbox address
  could forge "read" or "typing". MLS costs one application message.
- **Check edits and deletes in the core**: the core keeps no history, and a
  ledger of every received message's sender and arrival time would duplicate
  the host's store and grow the checkpoint. A shared pure function gives one
  rule without a second store.
- **Trust the sender's timestamp for the edit window**: a modified client could
  backdate or postdate. The recipient's own arrival time is the only clock it
  can trust; a recipient offline for a day accepts an edit that arrives with the
  original, which is harmless.
- **Typing as ordinary relay entries with a short TTL**: still stored, still a
  push per entry, and a sweep per mailbox. A live-only frame stores nothing.
- **A core ledger for group read counts**, like delivery: the host already
  holds the message and can count distinct readers; a ledger would add
  checkpoint state in the transaction code for no new guarantee.
- **A global read receipts switch**: a per-chat toggle lets a person keep
  receipts with most chats and turn them off for one.

## Consequences

- The relay learns each entry's class: a `quiet` entry is probably a receipt,
  edit, or delete, and a `signal` is probably typing, along with when it was
  sent. It could already guess much of this from size and timing. It still
  sees no content, sender, or target.
- Typing is lost when the recipient is offline, by design. Each lost typing
  message still uses an MLS generation, so a gap of more than 1000 generations
  (2.7 hours of continuous typing with nothing else delivered) would make the
  next message undecryptable; issue #130 tracks generation-gap bounds.
- A 1:1 edit or delete that arrives before its original, which only a nearby
  link can cause, is ignored.
- An edit that the sender made within 15 minutes but that arrives more than 15
  minutes after the original arrived is refused.
- A read receipt reveals when a person opened a chat. The per-chat toggle and
  its reciprocity are the control.
- App and terminal clients before this release refuse the new message kinds;
  a mixed chat shows edits and deletes only on updated devices.
- Quiet and live delivery need a relay that speaks mailbox protocol 6 and
  group relay protocol 10. Older relays still carry everything but typing.
