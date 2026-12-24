# Architecture decision records

These records explain decisions that a future contributor would otherwise
question. An accepted record is never edited. A new record supersedes it.
Earlier decisions live in
[SECURITY_MODEL.md](../SECURITY_MODEL.md) and [ROADMAP.md](../ROADMAP.md).

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-fresh-pairwise-session-replaces-a-confirmed-one.md) | A fresh pairwise session from a peer replaces a confirmed one | Superseded by [0004](0004-one-to-one-chats-are-two-member-mls-groups.md) |
| [0002](0002-post-quantum-only-asymmetric-cryptography.md) | Every asymmetric primitive is post-quantum only | Accepted |
| [0003](0003-mls-members-named-by-digest-with-keys-in-the-leaf.md) | MLS members are named by digest, with their keys in the leaf | Accepted (amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0004](0004-one-to-one-chats-are-two-member-mls-groups.md) | 1:1 chats are two-member MLS groups opened by a KeyPackage | Accepted (amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0005](0005-group-welcomes-are-dropped-once-on-the-group-relay.md) | Group Welcomes are dropped once on the group relay | Accepted |
| [0006](0006-a-headless-client-crate-owns-delivery-hosts-own-history.md) | A headless client crate owns delivery; hosts own history | Accepted (license settled by [0007](0007-the-sdk-path-is-mpl-2-0.md); amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0007](0007-the-sdk-path-is-mpl-2-0.md) | The SDK path is MPL-2.0 | Accepted (amends the license note in [0006](0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)) |
| [0008](0008-directory-vouched-contacts-carry-their-own-trust-level.md) | Directory-vouched contacts carry their own trust level | Accepted (amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0009](0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md) | Replaced capabilities read the coordinator log for a bounded time | Accepted |
| [0010](0010-receiving-while-locked-is-always-on.md) | Receiving while locked is always on | Accepted |
| [0011](0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md) | Attachments are encrypted blobs on the recipient's relay | Accepted (a 1:1 blob now has [fetches for every device](../design/attachments.md#relay-blob-protocol-1-on-blobws)) |
| [0012](0012-muting-a-chat-is-local-and-the-locked-alert-stays-generic.md) | Muting a chat is local, and the locked alert stays generic | Accepted |
| [0013](0013-the-sender-builds-link-previews.md) | The sender builds link previews | Accepted |
| [0014](0014-message-changes-and-presence-ride-in-mls.md) | Edits, deletes, read receipts, and typing ride in MLS | Accepted (amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0015](0015-blocking-reaches-into-groups.md) | Blocking reaches into groups | Accepted (amended by [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md)) |
| [0016](0016-one-to-one-messages-are-sealed-to-the-recipient.md) | 1:1 messages are sealed to the recipient | Accepted |
| [0017](0017-sdk-hosts-receive-while-suspended-through-a-spool.md) | SDK hosts receive while suspended through a spool | Accepted |
| [0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md) | One person uses several devices, each with its own identity | Accepted |
| [0019](0019-the-relay-keeps-push-registrations-on-disk.md) | The relay keeps push registrations on disk | Accepted |
| [0020](0020-pigeon-delivers-only-over-relays.md) | Pigeon delivers only over relays | Accepted |
| [0021](0021-crates-apps-and-sdks-each-have-a-directory.md) | Crates, apps, and SDKs each have a directory | Accepted |
| [0022](0022-a-host-may-hold-the-vault-key-and-the-identity-keys.md) | A host may hold the vault key and the identity keys | Accepted |
| [0023](0023-linked-devices-vouch-for-each-other.md) | Linked devices vouch for each other | Accepted (amended by [0024](0024-a-group-holds-linked-people-and-an-old-one-is-replaced.md)) |
| [0024](0024-a-group-holds-linked-people-and-an-old-one-is-replaced.md) | A group holds linked people, and an old one is replaced | Accepted |
