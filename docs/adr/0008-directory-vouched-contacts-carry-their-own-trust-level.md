# 0008. Directory-vouched contacts carry their own trust level

- Status: Accepted
- Date: 2026-12-04

## Context

ADR 0006 made `pigeon-client` a library that other apps embed. Many such apps
already have accounts: a user looks up a friend by username, not by scanning a
QR code. To start a chat, the host's server returns that friend's contact card
from a key directory it runs. Pigeon had two ways to add someone: an in-person
QR swap, which is verified, and a link, which opens as a message request the
other side must accept.

A directory lookup fits neither. It is not verified in person: whoever runs
the directory, or breaks into it, can return their own card for any account
and read that chat. Treating it as a link would make every chat in an
account-based app start with a request, which the operator rejected for these
hosts. `AGENTS.md` also forbids silent changes to identity or trust, so a
directory that later returns a different key for an account must not quietly
replace the contact the user knows.

## Decision

A contact has one `TrustLevel`: `Unverified` (a link, or a stranger's
request), `DirectoryVouched { directory, account }` (a host's key directory
mapped this account to this member id), or `VerifiedInPerson` (a mutual QR
swap, or a safety number compared and marked). A host adds a vouched contact
with `Client::add_vouched_contact(&Attestation)`, where the attestation holds
the card, the directory's name, and the account id. The two sides then message
directly, without a request, and a request already waiting from that member is
accepted. A level only rises: vouching never lowers a verified contact, and
only `mark_verified` reaches `VerifiedInPerson`. The client remembers which
member each directory account named. When the directory names a different
member for the same account, the client adds the new member as a separate
`DirectoryVouched` contact, leaves the old contact, its level, and its chat
unchanged, and returns a `DirectoryKeyChanged` event until the host
acknowledges it. A directory cannot vouch for a member the user blocked. Every
host shows the level on every contact ("vouched by <directory>" versus
"verified in person"), and safety numbers stay available at every level.

## Alternatives considered

- **Treat a directory card as verified.** Simple, but it hides that the host's
  server can swap keys, and it would make a directory compromise invisible.
- **Treat a directory card as a link (message request).** Honest about trust,
  but every chat in an account-based app would open with a request the other
  side must accept, which defeats the reason the host has accounts.
- **Replace the old contact when the directory's key changes.** That is the
  silent identity swap `AGENTS.md` forbids, and it is exactly what a
  compromised directory would do.
- **Hold the new key as a request until the user confirms.** Safer against a
  compromised directory, but a reinstall then looks like a stranger. The loud
  event and the separate contact give the host the same chance to warn without
  breaking the account-based flow. A host that wants the stricter rule can
  block the new member when it sees the event.
- **Store a `verified` flag plus an optional directory field.** Two fields
  would have to stay in sync; one enum makes "verified but unvouched" and
  "vouched with no directory" unrepresentable.

## Consequences

- A host's key directory is now part of the trust base for its vouched
  contacts. Its operator, or an attacker in it, can read new chats it
  vouches for. Comparing safety numbers detects that, so hosts must keep the
  safety number reachable for vouched contacts.
- The directory never learns anything new from Pigeon: the host does the
  lookup. The relay is unchanged and still zero-knowledge.
- A contact sealed before this decision with `verified: true` reads as
  `VerifiedInPerson`, and one without it as `Unverified`.
- Hosts must handle `DirectoryKeyChanged` and show it prominently. The CLI has
  no directory and never vouches, but prints the event if one appears.
- The level is per member id, so the safety number is unchanged by any level
  change.
