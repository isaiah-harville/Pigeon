# Trust levels

Every contact has a trust level. It says why the user believes that the
contact's key belongs to the person they think it does. Show the level next to
every contact, in every screen where the user picks someone to message.

| Level | How a contact gets it | What to show |
| --- | --- | --- |
| `Unverified` | A card from a link, or a stranger's message request | "Not verified" |
| `DirectoryVouched { directory, account }` | Your app's key directory mapped `account` to this contact's card | "Vouched by <directory>" |
| `VerifiedInPerson` | A mutual QR swap, or a safety number that the user compared and marked | "Verified in person" |

In Swift, the levels are `.unverified`, `.directoryVouched(directory:account:)`,
and `.verifiedInPerson`.

A level only rises, and only through a deliberate step. Vouching never lowers a
contact that is verified in person, and re-adding a card never changes the
level. [ADR 0008](../adr/0008-directory-vouched-contacts-carry-their-own-trust-level.md)
records the design.

## Add a contact

- **In person.** Show the user's card as a QR code (`card` and
  `card::qr_payload` in Rust, `cardQrPayload()` in Swift). The other user scans
  it and calls `add_contact` with `mutual` set to `true`. Both sides do the same.
  The contact starts at `VerifiedInPerson`.
- **By link.** Share `card::share_link` (Swift: `cardLink()`). The receiver calls
  `add_contact` with `mutual` set to `false`. The contact starts at `Unverified`
  as an outgoing request, and the first message is a message request that the
  other user accepts or declines.
- **From your account system.** If your app has user accounts, your server can
  keep each user's Pigeon card. Look the card up by account id, then call
  `add_vouched_contact` with an `Attestation` of the card, your directory's
  name, and the account id. In Swift, conform to `KeyDirectory` and call
  `addContact(account:from:)`. The two users message directly, without a
  request, whichever of them adds the other first.

## What vouching trusts

A vouched contact is as trustworthy as the server that runs your key
directory. Whoever runs that server, or breaks into it, can return their own
card for any account and read the new chats that it vouches for. Comparing
safety numbers detects that. Keep the safety number (`safety_number`, Swift:
`safetyNumber(memberId:)`) reachable from every contact. When the user marks it
as compared, call `mark_verified` (Swift: `markVerified(memberId:)`) to raise the
contact to `VerifiedInPerson`.

Both users see the same safety number, at every trust level.

## When a directory changes a key

If your directory later maps the same account to a different member id, the
client does not replace the contact that the user knows. It adds the new member
as a separate `DirectoryVouched` contact, and leaves the old contact, its level,
and its chat unchanged. It then returns a `DirectoryKeyChanged` event that names
the directory, the account, and both contacts.

Show this event prominently. A reinstall on the other user's phone looks like
this. So does a server that swaps in its own key. If your app wants a stricter
rule, block the new member when the event arrives.

A directory cannot vouch for a member that the user blocked.
`add_vouched_contact` refuses it until the user unblocks that member.
