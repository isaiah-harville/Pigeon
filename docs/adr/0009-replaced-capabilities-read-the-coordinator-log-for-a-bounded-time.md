# 0009. Replaced capabilities read the coordinator log for a bounded time

- Status: Accepted
- Date: 2026-12-04

## Context

Every MLS commit moves a group to a new epoch, and a member's relay capability
id is derived from the epoch, so each commit is followed by an admin's
`replace_capabilities`, which swaps the whole capability set. A member's
capability key stays the same; only its id changes. The member learns its new
id by applying the commit, which it reads from the group's coordinator log.

The relay dropped the old capability set at once. A member whose session was
down when the replacement landed then authenticated with the only id its core
knows, the replaced one, and was refused. It could not read the commit that
names its new id, so it could never use the group relay again. Dissolution
already had the same problem and solved it by keeping read access for one
TTL after the group is revoked.

## Decision

When a replacement removes a capability id, the relay keeps it as a
**replaced capability**: its id, public key, the time, and the generation the
replacement moved to. A replaced capability still answers the authentication
challenge, and the relay replies `replaced` instead of `ok`. That session may
read the coordinator log (`coordinator_fetch`) and nothing else: no message
fetch or advance, no append, no coordinator submission, no Welcome deposit,
no capability control, no push registration, no wake. A replaced capability
loses even that after `PIGEON_GROUP_REPLACED_CAPABILITY_TTL_SECS` (default:
`PIGEON_GROUP_TTL_SECS`, 30 days), or once 16 later replacements have landed.
A group keeps at most `PIGEON_GROUP_MAX_CAPABILITIES` replaced capabilities,
the newest first. They are stored durably with the group's authorization.

A client that gets `replaced` does not confirm the capability to its core. It
fetches the coordinator log from its last receipt, the core applies the
commit, and the client reconnects with the new capability id the core now
derives. If the log has nothing newer yet, it reconnects after its backoff
and reads again.

## Alternatives considered

- **Keep full access for the old set until every member moved**: a removed
  member would keep reading and appending messages, which a removal must end.
- **Let the client authenticate with its new id before it knows it**: the id
  is derived from the new epoch, which only the commit carries.
- **Carry the commit to absent members in their 1:1 chats**: one copy per
  member per commit, and members of a large group need not be contacts.
- **Read the coordinator log without authentication**: anyone who learned a
  coordination id could watch a group's commit traffic.

## Consequences

- A member offline through any number of commits up to the bounds catches up
  by itself, in the app and in `pigeon-client`.
- The coordinator log holds MLS commits encrypted under each epoch's keys
  (`PURE_CIPHERTEXT`). A current member could already read them; a removed
  member can decrypt only the commit that removed it. What a removed member
  gains is metadata: the count, size, and timing of later commits, until the
  TTL or the generation bound ends.
- The relay stores up to one more capability set per group.
- A `replaced` reply is new in group relay protocol 9. A client that does not
  know it treats it as a failed handshake, as it treated the refusal before,
  so older clients are no worse off.
