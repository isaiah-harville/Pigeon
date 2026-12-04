# 0005. Group Welcomes are dropped once on the group relay

- Status: Accepted
- Date: 2026-12-04

## Context

An MLS commit that adds members produces one Welcome for all of them. Each
member's ML-DSA-65 keys are inlined, so a Welcome grows about 20 KB per member:
2.6 MB for a 128-member group. The core sent each new member a copy of that
Welcome inside its 1:1 chat, through relay mailboxes that cap an entry at
256 KiB. So a group of 13 or more members could not be welcomed over the relay,
and filling a 128-member group queued 127 copies, 335 MB in all.

A member who joins through an invite link is not a contact. There is no 1:1
chat to carry its Welcome, so the core held the Welcome forever and the joiner
never joined.

## Decision

The admin whose add commit lands deposits that commit's Welcome once on the
group relay as a **welcome drop**, under a fresh random 256-bit **locator**.
The relay stores the opaque bytes, bounded in size and count, until they expire
or have been fetched a bounded number of times. Only after the relay confirms
the deposit does the admin send each new member a small **locator notice**: the
locator, the group relay URL, and the SHA-256 of the Welcome under
`pigeon/welcome-drop/v1`. A contact gets it inside the 1:1 chat. An invite
joiner gets it sealed to its reply inbox (HPKE, `pigeon.group-invite.welcome.v1`)
and signed by the invite mailbox key, like the invite reply.

The joiner fetches the drop by locator before it is a member: knowing the
locator is the only authorization. It accepts the bytes only if their hash
matches the notice, then joins as before. The Welcome is already encrypted to
each joiner's KeyPackage; the relay sees ciphertext only.

## Alternatives considered

- **Larger mailbox entries**: still one copy per member, 335 MB for a full
  group, and it does nothing for invite joiners.
- **Append the Welcome to the group's ordered log**: every existing member would
  download every Welcome.
- **Fetch by the joiner's relay capability**: the joiner would have to wait for
  the admin's capability update to land, and the fetch would name the member.
  The locator names nothing.

## Consequences

- An admin uploads each Welcome once. A joiner downloads it once.
- The relay learns that a group deposited N bytes for up to `readers` readers,
  and when a connection fetched it. It already sees each new member connect to
  the group soon after, so this links nothing new. It cannot read the Welcome.
- A drop expires after its TTL (7 days by default). A joiner who comes online
  later cannot join and must be invited again.
- The group relay protocol is version 9; drops need it.
