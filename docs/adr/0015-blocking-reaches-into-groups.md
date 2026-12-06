# 0015. Blocking reaches into groups

- Status: Accepted
- Date: 2026-12-05

## Context

Blocking someone refuses their 1:1 messages, message requests, and
KeyPackages, and forgets their chat. Groups were left out in two ways:

1. **A blocked person could still add you to a group.** `pigeon-core` joined
   any Welcome a pending fetch named, whoever made the commit. A blocked admin
   who approves your earlier request to join by link, or whose notice you
   received just before you blocked them, could put you in their group.
2. **A blocked member's messages in a group you already share** showed like
   anyone else's, with alerts and unread counts.

A client cannot stop receiving a member's group messages. Every member
decrypts every message in the group's order to stay in the group's epoch, and
the group's acknowledgements count on it. Dropping them in the core would
break the group for the person who blocked, not for the blocked person.

## Decision

- **The core refuses a blocked adder's Welcome.** When a fetched Welcome's
  sender, the member whose commit added this client, is on the block list,
  `pigeon-core` consumes the fetch and does not join. The transaction keeps no
  MLS state from the Welcome and raises no event. If the Welcome answers an
  approved join by invite link, that join ends as rejected, so a host stops
  showing it as in progress. Because it lives in the core, the app,
  `pigeon-client`, and the CLI all agree.
- **A blocked member's messages in a shared group are collapsed, not hidden.**
  The core still delivers them. The app shows each as "Message from a blocked
  person", and a tap shows it until the chat closes. They raise no banner or
  notification, count as no unread message, and are left out of the chat list
  preview, reply quotes, search, and reaction counts. The check runs when the
  app shows them, so unblocking shows them again. `pigeon-client` exposes
  `Client::is_blocked` so a host can do the same with an event's `from`.

## Options not taken

- **Hide a blocked member's messages completely.** A member who cannot see
  that someone is speaking cannot follow the replies to them, and can be
  confused about what the group is discussing. Signal collapses them for the
  same reason.
- **Leave the group automatically.** Blocking one member should not cost the
  user the group. They can leave themselves.
- **Mark the event in the core.** A `sender_blocked` flag fixed at receipt
  would not change when the user unblocks, and the host already knows its
  block list.

## Consequences

- The blocked adder's client counts the refused member as added: the commit
  landed, so the group's roster names them until an admin removes them. The
  refused member holds no group keys and reads nothing.
- The blocked adder learns nothing new: the refusal sends nothing back.
- Messages from a blocked member still reach the device and are stored
  encrypted with the rest of the group's history.
