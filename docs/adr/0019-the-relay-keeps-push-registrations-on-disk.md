# 0019. The relay keeps push registrations on disk

- Status: Accepted
- Date: 2026-12-21

## Context

A relay with an APNs gateway kept device tokens in memory only. Every restart
forgot them, and each relay release restarts the official relay. A phone
registers again only when Pigeon opens a connection to its mailbox, so after a
restart it got no alert for new messages until its owner opened the app. The
app's own notification extension cannot help: it runs only when a push arrives,
and it never registers.

Registrations also never expired. The registry holds 50,000 mailboxes and
refuses more, so abandoned or made-up ones could block new phones until the
next restart.

## Decision

- **The relay stores each registration** in `push.sqlite3`: the mailbox
  address (or a group reader's scope), the device token, and the day it was
  last registered. Nothing finer than a day is stored.
- **A registration lasts 90 days without renewal**
  (`PIGEON_APNS_TOKEN_TTL_DAYS`, at most 365). Each `register_push` renews it.
  The app sends one every time its mailbox connection authenticates, and an app
  on the Pigeon SDK also sends one from its extension on every push. Mail waits
  30 days, so a phone left closed for a month still gets alerts, with room to
  spare.
- **Deletion is immediate.** `unregister_push`, a token APNs reports as no
  longer active, and expiry each delete the row, overwrite it
  (`secure_delete`), and empty the write-ahead log before the relay goes on.
- **Only the owner can read the file**, tokens are never logged, and a relay
  without APNs settings deletes the file at start.
- **One source cannot fill the registry.** Past half of the 50,000, each source
  address has a small allowance, as for every other relay budget.

## Options not taken

- **Keep tokens in memory.** It leaves nothing on disk, but every deploy
  silences phones that are not open, and delivery to a locked phone is a
  product requirement.
- **Encrypt the file.** The relay has to read it at start, so the key would sit
  next to it. Disk encryption by the operator protects against the same thief.
- **Store a hash of the mailbox.** The relay needs the mailbox only to match a
  deposit, so a hash would work, but the mailbox database on the same disk
  lists the addresses to test it against.

## Consequences

- Whoever gets the relay's disk or a backup can link a device token to a
  mailbox address, for up to 90 days after the last registration. They read no
  message and get no name or phone number from it. Before, that took access to
  the running relay's memory.
- An older relay ignores the file, so an opt-out it receives does not reach it.
  An operator who rolls back deletes the file.
- A backup keeps what it copied, including registrations deleted since.
- A Pigeon phone that is not opened for 90 days stops getting alerts until the
  app is opened, even if its extension kept collecting mail.
