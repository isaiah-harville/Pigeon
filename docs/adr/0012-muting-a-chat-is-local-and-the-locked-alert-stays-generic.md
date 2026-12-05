# 0012. Muting a chat is local, and the locked alert stays generic

- Status: Accepted
- Date: 2026-12-05

## Context

People expect to mute one chat for an hour, a day, a week, or for good, and
still see its unread count. Pigeon raises an alert in three ways:

1. **In front and unlocked.** The app decrypts each message and shows its own
   in-app banner with the sender and text. Through 2.0.1 the relay's push also
   arrived, and the app asked iOS to show its alert, so every message alerted
   twice.
2. **Running in the background with the vault key in memory.** The app decrypts
   and posts a local, content-free "New message" notification.
3. **Not running, or locked after a cold launch.** The notification service
   extension spools the ciphertext and shows the relay's fixed, content-free
   alert. It never decrypts (`AGENTS.md`, Security Invariants), so it cannot
   tell which chat a push is for.

Group messages raised no alert at all.

## Decision

A chat's mute and read marker live in the encrypted store with the rest of its
history (`ConversationSettings`), and nothing about them leaves the phone.

- In cases 1 and 2, a muted chat raises no banner, sound, or notification.
  Its messages still count as unread. Group messages now alert the same way as
  1:1 messages.
- In case 1, the app no longer presents the relay's push alert, because its own
  banner already covers the message and honors mute. Locked, or in the
  background, the relay's alert shows as before.
- In case 3, a muted chat's message still produces the generic alert. The chat
  settings screen says so.

## Options for case 3 not taken

- **Apple's notification filtering entitlement**
  (`com.apple.developer.usernotifications.filtering`) lets the extension drop
  an alert. It needs Apple's approval, and it does not solve the problem alone:
  the extension still cannot tell which chat a push is for without decrypting.
  It would allow one narrow mode: drop every alert while every chat is muted.
  That is worth requesting if users ask for it.
- **A suppression flag on the relay**, so the relay sends a silent push for
  muted senders, tells the relay who muted whom. That breaks the zero-knowledge
  relay rule and is ruled out.
- **A mailbox per chat**, so the extension could map a mailbox to a chat
  without decrypting, lets the relay link traffic per chat. It is a protocol
  change with a privacy cost and is not recommended.

## Consequences

- An unlocked user sees exactly one alert per message, and none for a muted
  chat.
- A locked or not-running phone still alerts for a muted chat. This is the
  price of an extension that never decrypts.
- Stores written before this change have no read markers. Their chats count as
  read up to their newest message, so an upgrade does not flag the history as
  unread.
