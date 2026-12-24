# Formal models of Pigeon's own protocol layers

MLS itself has published security analyses. The protocol steps that Pigeon
adds to MLS have none. This directory holds
[ProVerif](https://bblanche.gitlabpages.inria.fr/proverif/) models of each
of those steps:

- Opening a 1:1 chat from a QR card, and card updates (`first_contact.pv`).
- Proving ownership of a relay mailbox (`mailbox_ownership.pv`).
- Fetching a group Welcome from a relay (`welcome_drop.pv`).
- Joining a group by invite link (`invite_link.pv`).
- A group relay's capability check across a capability replacement
  (`group_capability.pv`).
- Registering a group on a relay, the coordinator's order for commits, and
  moving a group to a new coordinator (`group_coordination.pv`).
- Moving an identity to a new phone (`identity_move.pv`).
- Attachments stored as encrypted blobs on a relay (`attachments.pv`).
- Edits, deletes, read receipts, and delivery receipts (`message_changes.pv`).
- Sealing a 1:1 message so a relay sees only its recipient
  (`sealed_sender.pv`, `sealed_sender_unlinkable.pv`).
- A host directory's signed lists of an account's devices (`device_list.pv`).
- Changing which devices of a person are in a group (`group_devices.pv`).
- Taking a group over from admins who lost every device (`lost_admins.pv`).
- Changing which linked devices of a person are in a group (`linked_groups.pv`).
- Replacing a group of devices with a group of linked people (`group_upgrade.pv`).
- Message history sealed for a store that is not trusted (`sealed_history.pv`,
  `sealed_history_names.pv`).
- Giving old messages to a new device that the person approved
  (`device_approval.pv`).
- A backup of message history that a recovery key opens (`recovery_backup.pv`).
- Devices of one person that vouch for each other, with no directory
  (`linked_devices.pv`), and the code that a person types to link one
  (`device_linking.pv`), also when the new device scans (`device_linking_other_way.pv`).

ProVerif checks each security property against an attacker who controls the
network, for any number of users and sessions. Each section below says what
else the attacker controls in that model: every relay, a removed or dishonest
member, or the nearby link during an identity move.

A pass means the property holds in the model. It does not mean the Rust or
Swift code is correct, or that ML-KEM-768 and ML-DSA-65 are secure. The model is
a hand-written description of the code. Each step names the function it stands
for, so a reviewer can check the match.

## Run it

```sh
scripts/verify-protocols.sh               # every model, then every broken variant
scripts/verify-protocols.sh first_contact # one model
scripts/verify-protocols.sh --no-mutants  # skip the broken variants
```

The first run builds ProVerif 2.05 from its source tarball, pinned by SHA-256,
into `~/.cache/pigeon-tools`. That build needs OCaml. Install it with
`brew install ocaml` on macOS, or `sudo apt-get install ocaml` on Debian and
Ubuntu. Later runs take a
few seconds. ProVerif logs, with attack traces, go to
`target/verify-protocols/`. CI runs the same command in the `Formal` workflow.

The script also checks that no Pigeon domain string, such as
`pigeon/mailbox-challenge/v1`, is a prefix of another. The models treat each
domain-separated message as distinct, and that is only true while the strings
are prefix-free.

## What is proved

Each property holds for unbounded sessions and members, in the symbolic model
described under [Assumptions](#assumptions).

### First contact (`first_contact.pv`)

Alice scans Bob's card, sends a KeyPackage, and joins the chat Bob creates
([ADR 0004](../docs/adr/0004-one-to-one-chats-are-two-member-mls-groups.md)).

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `adder-joins-only-the-card-owners-chat` | A chat Alice joins as Bob's was created by the root key behind the member id she scanned, for her, with the same group secrets, and she joins it once. | A relay that answers Alice's KeyPackage with its own chat reads everything she sends "to Bob". |
| `owner-chat-answers-an-issued-key-package` | Each chat Bob creates for Alice answers a KeyPackage Alice issued for Bob, and a replayed KeyPackage opens no second chat. | A relay replays or redirects an old KeyPackage and Bob opens a chat Alice never asked for. |
| `first-message-stays-secret` | The first message Alice sends after the Welcome stays secret if Bob is honest. | A relay reads the messages queued before the chat opened. |
| `owner-reply-stays-secret` | Bob's message in the chat stays secret if Alice is honest. | A relay reads Bob's side of the chat. |
| `adder-accepts-only-the-owners-messages` | Every message Alice accepts in the chat was sent by Bob in that chat. | Someone else speaks as Bob. |
| `owner-accepts-only-the-adders-messages` | Every message Bob accepts in the chat was sent by Alice in that chat. | Someone else speaks as Alice. |
| `card-update-names-its-sender` | A card update either side accepts in a chat names the chat's peer, even when that peer is dishonest. | A contact sends a card with someone else's member id and moves where Alice delivers to that person. |
| `recorded-account-is-one-the-peer-named` | The account a client records for an honest contact is one that contact named in the chat. | A relay changes which account a device says it belongs to. |
| `offered-list-is-one-the-peer-attached` | A device list a client keeps for an honest contact is one that contact attached in the chat. | A relay swaps the list that comes with a first message. |

Code: `crates/pigeon-core/src/pairwise/mod.rs` (`issue_key_package`,
`PeerKeyPackage::parse`, `create`, `PairwiseWelcome::is_for`, `join`,
`encrypt`, `decrypt`), `crates/pigeon-core/src/client/transaction/pairwise/inbound.rs`
(`stage_receive_key_package`, `stage_receive_welcome`, `admit_payload`),
`crates/pigeon-core/src/client/transaction/pairwise/outbound.rs` (`stage_key_package`,
`stage_key_package_again`),
`crates/pigeon-core/src/identity/mls_leaf.rs` (`MemberId::of`,
`MlsLeafBinding::pairwise`, `MlsLeafBinding::from_leaf`), and
`crates/pigeon-core/src/identity/mls.rs` (`MlsIdentityBinding`, `binding_message`).

The model also lets every honest member answer relay mailbox challenges with
the same root key. So the first-contact properties catch a mailbox challenge
that loses its domain string. Without that string, a relay could get Alice's root key to sign
an MLS identity binding for a leaf key that the relay holds.

When both sides send KeyPackages before either chat exists, the side with the
higher member id sends its outstanding KeyPackage again
(`stage_key_package_again`). The attacker already holds those bytes, and a
fresh KeyPackage for an expired one is another run of the adder, so the model
covers the resend without a step of its own.

A card update carries relay URLs. They are unauthenticated delivery hints, as
are the relay URLs that a KeyPackage carries. The model leaves them out,
because the attacker controls delivery anyway. Honest members send only their own card, so
the model checks the receive side against a dishonest peer.

### Relay mailbox ownership (`mailbox_ownership.pv`)

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `relay-grants-a-mailbox-only-to-its-key-holder` | An honest relay opens a mailbox only for a connection that returned the address's key and that key's signature over this relay's fresh nonce, once per nonce. | Anyone reads and acknowledges someone else's ciphertext, which deletes it before the owner sees it. |
| `challenge-answer-names-the-relay` (known gap) | Expected to fail. The owner's answer does not say which relay it was for. | See [Findings](#findings). |

Code: `crates/pigeon-relay/src/mailbox/connection.rs` (`Subscribe` and `Auth`
handling, `pending_challenge`), `crates/pigeon-relay/src/mailbox/mod.rs`
(`verify_ownership`, `mailbox_address`, `challenge_transcript`), and the client
transcript in `crates/pigeon-core/src/identity/contact.rs`
(`mailbox_challenge_transcript`, which `pigeon-client` signs through
`sign_relay_challenge`, for the app too).

### Welcome drops (`welcome_drop.pv`)

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `member-joins-only-a-noticed-welcome` | A member joins only the group an admin added it to, with the secrets that admin's Welcome carried, and applies each Welcome once. | A relay swaps the stored Welcome and puts the member in a group of the relay's choosing. |

Code: `crates/pigeon-core/src/client/transaction/group_welcome.rs`
(`keep_group_welcome`, `stage_send_group_welcomes`, `stage_fetch_welcome`,
`take_fetched_welcome`, `welcome_hash`) and
`crates/pigeon-core/src/client/transaction/group_join.rs`
(`stage_apply_group_welcome`).

### Joining a group by invite link (`invite_link.pv`)

An admin shares a link that carries a ticket: the group, a fresh invite
mailbox key, a fresh ML-KEM-768 inbox key, and a random bearer secret. A
joiner seals a root-signed request to the inbox key. The admin approves or
declines it with a reply that the invite mailbox key signs and that is sealed
to the joiner's own reply inbox. An approved joiner sends its join material
to the inbox, and the admin adds it and sends the Welcome notice the same way
as the reply ([ADR 0005](../docs/adr/0005-group-welcomes-are-dropped-once-on-the-group-relay.md)).
The attacker runs every relay, holds every public key in the run, may receive
any link, and may hand an honest member a link of its own.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `only-link-holders-can-request` | A request the admin accepts comes from an honest member who was given the link, or the link leaked. | The relay, which sees the invite mailbox, asks to join, and a public link lets it in. |
| `admin-accepts-only-requests-their-signer-made` | A request the admin accepts as an honest member's was made by that member for this link, and the admin accepts it once. | Someone puts a request in another member's name, and the admin approves a person who never asked. |
| `joiner-acts-only-on-the-admins-reply` | An approval or decline the joiner acts on is the one the link's admin sent for this request, and the joiner acts on it once. | A relay tells a joiner it was approved or declined when the admin said otherwise. |
| `admin-adds-only-requests-it-approved` | The admin adds a member through a link only for a request it approved. | A requester on a private link joins after the admin declined it, or before the admin decided. |
| `admin-adds-only-the-member-who-asked` | An honest member that the admin adds through a request sent its join material for that link and that request, and each material adds it once. | Someone who was approved uses another member's join material, and the admin adds a person who did not ask through this link. |
| `joiner-joins-only-the-links-group` | A joiner joins only the group the link's admin added it to, with that admin's Welcome, once. | A relay swaps the Welcome notice or the Welcome and puts the joiner in a group of its choosing. |
| `join-request-stays-secret` | The sealed request, and with it who is asking, stays secret from everyone but the inbox's holder, even when the link leaks. | The relay, or anyone with the link, learns who asked to join. |

Code: `crates/pigeon-core/src/identity/group/invite/ticket.rs`
(`GroupInviteTicket::digest`), `invite/intent.rs`
(`GroupInviteIntent::create`, `verify`), `invite/inbox.rs` (`seal_request`,
`open_request`, `seal_material`, `open_material`, `sign_mailbox_challenge`),
`identity/group/reply.rs` (`GroupInviteReply::create`, `verify`,
`GroupInviteReplyInbox::open_reply`, `check_join_request`),
`identity/group/request.rs` (`GroupJoinRequest`), `identity/group/welcome.rs`
(`seal_welcome`, `open_welcome`), `identity/group/material.rs`
(`GroupJoinMaterial::issue_for`, `verify_for_requester`),
`identity/group/hpke.rs` (`seal`, `KemInbox::open`), `identity/mls.rs`
(`ReservedKeyPackage::issue`, `leaf_binding_for`), and
`crates/pigeon-core/src/client/transaction/group_invite/inbox.rs`
(`stage_create_group_invite`, `stage_start_group_invite_join`,
`stage_apply_group_invite_inbox_envelope`, `decide_invite_request`) and
`group_invite/replies.rs` (`stage_apply_group_invite_reply`,
`invite_welcome_item`). The link itself
(`apps/ios/Pigeon/Core/Groups/GroupInviteLink.swift`,
`crates/pigeon-client/src/client/invite.rs` `parse_link`) only carries the ticket
bytes, and `crates/pigeon-client/src/invite/` only carries ciphertext.

The model gives the attacker more than the real relay sees. It publishes the
inbox and reply inbox KEM keys, each KeyPackage's init key, and the group's
ids. So the bearer secret is the only part of the ticket the attacker lacks.

A request is one thread in the model, so a check that finds a stored request
by id (`request_index`) is a match on that thread's request id. A decline, a
stale ticket (`Expired`), and a full group (`Full`) all send a reply with no
join request and end the join, so the model has one declined status for the
three. A public link approves at once and a private link waits for the
admin. The model lets the attacker choose each decision, which covers both.
The inbox's list of consumed request ids is a `restriction`: an inbox accepts
each request id once.

#### Findings

1. **No attack found.** Every property holds at HEAD.
2. **The request id is a shared secret, and it does more than it looks.** The
   joiner's random request id travels only inside the sealed request. The
   reply and the Welcome notice are sealed under the ticket digest and that
   request id as associated data, so only the inbox's holder can seal either
   one for this joiner. Removing either inbox key signature (on the reply in
   `GroupInviteReply::verify`, or on the notice in `open_welcome`) leaves
   every property proved. The signatures still matter if the request id
   leaks: with the request id published, removing both signatures breaks
   `joiner-acts-only-on-the-admins-reply`, and with the signatures in place it
   holds. The request id's secrecy also carries two properties that no
   signature backs. With the request id published, ProVerif breaks
   `admin-adds-only-the-member-who-asked` and
   `joiner-joins-only-the-links-group`. In that trace, Mallory sends her own
   request under the joiner's request id and reply key, the admin approves
   it, and the joiner accepts the reply, because neither the reply nor the
   notice names whose request it answers. The code draws the request id from
   the system's random source and never sends it outside a seal, so this is
   not an attack on the code.
3. **Some checks are redundant in the model.** Removing any one of these
   leaves every property proved:
   - The inbox key's signature on the reply and on the Welcome notice (see 2).
   - The `pigeon/mailbox-challenge/v1` domain on both inbox keys' challenge
     answers. A relay can then get either key to sign any bytes, but the
     reply and the notice still need the request id to be sealed.
   - `check_join_request`'s signature and group checks on the joiner's side.
     The reply that carries the join request is already authenticated.
   - The admin's material checks other than the requester check: the group
     match, the reserved consumer (`leaf_binding_for`), the reservation
     signature, and the member keys signature. The material is sealed to the
     inbox, so the attacker can only pass on material that a member sent to
     the attacker's own inbox, and the requester check refuses that.
   These checks are defense in depth. The member keys and consumer checks
   also guard the group policy and the direct add path, which this model
   leaves out.
4. **`material.member_identity() == intent.requester_identity()` is
   load-bearing.** Without it, ProVerif finds this attack on
   `admin-adds-only-the-member-who-asked`:
   1. Mallory holds Alice's public link to group G. She asks to join, and
      Alice approves. Mallory opens the reply and keeps Alice's signed join
      request.
   2. Mallory makes her own ticket with G's ids and her own inbox keys, and
      gives Bob the link.
   3. Bob asks to join through it. Mallory approves with Alice's join request.
      Bob issues join material reserved for Alice and seals it to Mallory's
      inbox.
   4. Mallory seals Bob's material to Alice's inbox under her own approved
      request. Alice adds Bob, though Bob never asked through her link.

#### Assumptions

- **HPKE is ideal.** Only the KEM private key opens a seal, and only under
  the same info string and associated data. The four info strings
  (`pigeon.group-invite.request.v2`, `.material.v2`, `.reply.v2`,
  `.welcome.v1`) are distinct constants.
- **The ticket digest is a one-way hash** of the whole ticket, bearer secret
  included.
- **MLS is abstracted as in `welcome_drop.pv`.** The KeyPackage is its init
  key and its issuer's root. The Welcome encapsulates the group secret to the
  init key and carries a GroupInfo signed by the admin's root.
- **The inbox keys answer any relay's mailbox challenge.** Both inbox keys
  sign `pigeon/mailbox-challenge/v1 || nonce` for any nonce, though the code
  signs only 32-byte nonces.

#### Not covered

- Revoking a link and its expiry. `stage_revoke_group_invite` and expiry
  delete the invite's inbox state, so nothing remains that could open a
  request. That is local state, which ProVerif's model of unbounded sessions
  cannot take back, so the model leaves it out. Use limits
  (`MAX_REQUESTS_PER_INVITE`, `MAX_ACTIVE_INVITES`, `MAX_INVITE_JOINS`) are
  left out too.
- Whether the requester's identity is unlinkable across requests. The model
  proves the sealed request stays secret, not that the relay cannot tell two
  requests from the same member apart (an equivalence property).
- The group policy checks in `decide_invite_request` (admin role, dissolved,
  stale ticket, member limit, `can_invite`) and the Add commit itself.
- The joiner does not compare the group it joins with the ticket's group id.
  It trusts the notice the ticket's inbox key vouches for, so the link is the
  root of trust. A link from Mallory leads to Mallory's group.
- Relay URLs, including the check that a notice names the ticket's relay.

### Group relay capabilities (`group_capability.pv`)

Each MLS commit is followed by an admin's capability replacement. A capability
the replacement removed can still authenticate, but only to read the
coordinator log ([ADR 0009](../docs/adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md)).
The model runs one group through one replacement. One member keeps its key
under a new capability id. The attacker holds the key of a member that the
replacement removed. Sessions opened before the replacement keep sending
requests after it.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `relay-grants-a-capability-only-to-its-key-holder` | An honest relay opens a session for a capability only on a fresh answer to its own nonce from that capability's key, once per answer. | Someone without the key reads, appends to, or controls the group's relay log. |
| `replaced-capability-reads-only-the-coordinator-log` | Message fetch, advance, and append, coordinator submission, Welcome deposit, capability control, and push registration succeed only for a capability in the current set. | A removed member keeps reading the group's ciphertext or keeps writing to it after the replacement. |

Code: `crates/pigeon-relay/src/group/connection/authentication.rs` (`challenge`,
`answer`), `crates/pigeon-relay/src/group/protocol.rs` (`challenge_transcript`,
`verify_challenge`), `crates/pigeon-relay/src/group/store/delivery.rs`
(`resolve_capability`, `activate`, `can_read`, `can_append`,
`replace_capabilities`), `crates/pigeon-relay/src/group/store/replaced.rs` (`retire`,
`is_replaced`, `can_read_coordinator`), the request gates in
`crates/pigeon-relay/src/group/connection/session.rs` and `welcome_drop.rs`
(`deposit`), and the client transcript in `crates/pigeon-core/src/group/relay.rs`
(`challenge_transcript`).

### Identity move (`identity_move.pv`)

The old phone sends its identity to a new phone over a nearby link, then
retires it. The old phone sends a fresh ML-KEM-768 encapsulation key, and the
new phone encapsulates to it. Both phones derive one AES-256-GCM key for each
direction and a 12-digit code from the shared secret and the transcript. The
person holding both phones taps "Codes match" on each only when the two codes
are equal. The old phone then sends the root seed, scoped signing seeds, core
checkpoint, and app state. The new phone stages them, and it activates them
only after the old phone retires the identity and sends a root-signed receipt.
The attacker controls the nearby link and can be either phone's peer.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `root-seed-stays-secret` | The attacker never learns the root seed. | Someone nearby copies the identity, reads the person's chats, and speaks as them. |
| `moved-state-stays-secret` | The attacker never learns the scoped signing seeds, core checkpoint, and app state that travel with the root seed. | Someone nearby gets the person's MLS group secrets and signing keys. |
| `new-phone-stages-only-the-confirmed-old-phones-archive` | The new phone stages only the archive bytes that the old phone in the person's hands sent in this move, and stages each archive once. | An attacker installs an identity it holds on the person's new phone. |
| `old-phone-sends-only-to-the-confirmed-new-phone` | The old phone sends the archive only under keys that the new phone in the person's hands derived in this move. | An attacker's phone receives the identity in place of the new phone. |
| `new-phone-activates-only-after-the-old-phone-retires` | The new phone activates an identity only after the old phone that held it retired it in this move, once. | Both phones run the same identity and MLS state, which forks the state and reuses keys. |
| `move-frames-keep-direction-and-order` | Each frame a phone takes at position n is the frame its peer in this move sealed toward it at position n. | A frame is replayed, reordered, or sent back to its sender, for example a chunk taken twice. |

Code: `apps/ios/Pigeon/Core/Identity/IdentityMoveChannel.swift` (`accept`,
`complete`, `deriveKeys`, `seal`, `open`, `associatedData`),
`IdentityMoveCoordinator.swift` (`connected`, `receiveHello`, `confirmCode`,
`advanceAfterConfirmation`, `sendArchiveIfNeeded`, `receiveSecure`,
`receiveChunk`, `receiveArchiveEnd`, `receiveStaged`, `prepareRetirement`,
`receiveRetired`), `IdentityMoveStage.swift` (`stage`, `acceptRetirement`,
`activate`, `retirementMessage`, `isValidRetirement`),
`IdentityMoveSourceJournal.swift` (`prepare`, `receipt`, `finish`),
`IdentityMoveArchive.swift`, `apps/ios/Pigeon/Core/Session/SessionManager.swift`
(`prepareIdentityMoveArchive`), `apps/ios/Pigeon/PigeonApp.swift`
(`retireSourceForMove`), and `apps/ios/Pigeon/Features/Home/IdentityMoveView.swift`
(`codeContent`, the code the person compares).

The model has a `Person` process for each move. It reads both screens and taps
both phones only when the codes are equal. A tap answers the code on its own
screen, so the model passes that code with the tap. Without it, ProVerif
cannot tell a tap for one code from a tap for another in the same move.

Each phone takes its peer's packets in the order an honest peer sends them.
The code dispatches on the packet kind (`receiveSecure`). Before both taps,
any kind but `confirmed` ends the move. After both taps, the channel takes only
frames the peer sealed, in the peer's order. The model sends the archive as two
chunks: the transfer id and root seed, then the rest. Two chunks are enough
for a replayed or swapped chunk to show up.

The root key also answers relay mailbox challenges in the model, before and
after the move.

#### Findings

1. **A person in the middle can search for a matching code.** This is outside
   the symbolic model, which treats the code as a full HMAC. The code has 12
   decimal digits, about 2^40 values, and nothing commits either phone's
   contribution before the other phone's code is fixed. An attacker in the
   middle sends its own encapsulation key to the new phone, which shows its
   code and returns a ciphertext. The attacker decapsulates it and so knows
   that code. Only then does the attacker send a ciphertext to the old phone,
   and it can try fresh encapsulations until the old phone's code matches.
   That takes about 10^12 tries of ML-KEM-768 encapsulation, HKDF, and HMAC,
   done while the person waits. This is inferred from the code, not
   measured. A hash commitment from the old phone, revealed after the
   ciphertext arrives, would leave the attacker one guess in 10^12 per
   attempt.
2. **Some checks are redundant in the model.** Removing any one of these
   leaves every property proved:
   - The old phone's check in `receiveHello` that the reply names its
     transfer id.
   - Each phone's wait for the peer's `confirmed` packet. The person's taps
     already gate both phones.
   - The staged digest check in `prepareRetirement`.
   - The digest check in `receiveArchiveEnd` and the archive's transfer id
     check.
   - The receipt signature check in `acceptRetirement`, even when the mailbox
     challenge loses its domain string.
   - The transfer id in the frame's associated data, and the transcript in
     the master key salt and in the code.
   - The direction byte in the frame's associated data, or the separate key
     for each direction. Removing both lets a phone take its own frame back
     and breaks `move-frames-keep-direction-and-order`.
   - The sequence check or the archive digest check, for the archive.
     Removing both lets the new phone stage a chunk twice and breaks
     `new-phone-stages-only-the-confirmed-old-phones-archive`.

   These checks are defense in depth. The receipt signature also guards the
   staged marker that `activate` reads again at startup, which the model
   leaves out.

#### Not covered

- Resuming a move. A source whose journal holds a prepared move reuses its
  transfer id and resends only the receipt. A new phone with a pending stage
  refuses another transfer id. Startup runs `activate` again after an
  interrupted import. The model runs each move once with a fresh transfer id.
- Discarding an unretired stage, the owner authentication before a move, and
  Clean Slate itself. The model treats retirement as one step.
- The old phone's freeze. The model does not check that the old phone stops
  changing its MLS state after it exports the checkpoint.
- The 12-digit truncation of the code (see finding 1), the archive's size and
  content bounds, and MultipeerConnectivity's peer selection and encryption.
- Compromise of either phone, Keychain and file protection classes, and
  denial of service. The attacker can always make a move fail.

### Attachments (`attachments.pv`)

The sender seals each 1 MiB chunk of an attachment under a fresh AES-256-GCM
key and stores each sealed chunk on a relay as a blob named by its hash, the
locator. The MLS message carries a pointer with the locators in order and the
key ([ADR 0011](../docs/adr/0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md)).
A group blob put is signed by the uploader's group capability key. The app
keeps received media on disk sealed under the vault key. The attacker runs
every relay a reader fetches from. In some groups it is also a member, so it
holds every attachment key sent there. It always holds the key of a
capability that a replacement removed. One relay is honest, for the relay
properties.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `reader-opens-only-the-senders-attachment` | A reader opens an attachment only as its honest sender sealed it: every chunk, in the pointer's order, with that pointer's key. This holds when the attacker is a member who holds the key. | A relay or a member swaps, reorders, or splices chunks, from this attachment or another one, and the reader sees content the sender never sent. |
| `app-shows-only-the-senders-attachment` | What the app shows for an honest sender's attachment is what that sender sealed, even when a member who holds the key sends a pointer that shares its first chunk. | A member makes the app show their bytes as another member's attachment. See the findings in this section. |
| `attachment-stays-secret` | In a group with no dishonest member, the plaintext and the key stay secret. | A relay reads the media it stores. |
| `relay-stores-a-group-blob-only-for-its-signer` | An honest relay stores a group blob under a capability only if that capability's key signed the group, the capability id, the locator, and the reader count. | Someone without the key fills a group's quota, or sets how many fetches a blob gets. |
| `only-a-current-capability-stores-a-group-blob` | Only a capability in the group's current set stores a group blob. A replaced capability does not. | A removed member keeps storing blobs charged to the group. |
| `relay-serves-only-the-bytes-a-locator-names` | An honest relay serves under a locator only bytes that hash to it. | Someone who learns a locator first stores other bytes under it. A put of a stored locator changes nothing, so the sender's real blob is never stored and every reader gets an error. |
| `media-store-opens-only-what-it-saved` | The app's media store opens a segment only as it saved it: the same attachment id, index, segment count, and size. | Someone who can rewrite the app's files moves segments between attachments, reorders them, or cuts them off. |

Code: `crates/pigeon-core/src/attachment/chunk.rs` (`AttachmentSealer::new`, `seal`,
`AttachmentOpener::open`, `open_all`, `nonce`, `associated_data`),
`crates/pigeon-core/src/attachment/mod.rs` (`blob_locator`, `blob_put_transcript`),
`crates/pigeon-core/src/client/transaction/relay_signing.rs` (`sign_group_blob_put`),
`crates/pigeon-client/src/attachment/transfer.rs` (`upload`, `store_on`, `fetch`),
`crates/pigeon-relay/src/blob/mod.rs` (`Blob::verify`),
`crates/pigeon-relay/src/blob/connection.rs` (`store`, `authorize`, `get`),
`crates/pigeon-relay/src/group/protocol.rs` (`blob_put_transcript`,
`verify_blob_put`), `crates/pigeon-relay/src/group/store/delivery.rs`
(`resolve_capability`, `can_append`),
`apps/ios/Pigeon/Core/Media/MessageAttachment.swift` (`id(of:)`),
`apps/ios/Pigeon/Core/Session/SessionManager+Attachments.swift`
(`fetchAttachment`), `crates/pigeon-client/src/attachment/transfer.rs`
(`fetch`), and `apps/ios/Pigeon/Core/Storage/MediaStore.swift` (`save`,
`segment`, `header`, `readSegment`, `associatedData`).

The MLS message that carries a pointer is a channel that only honest senders
write to. MLS encrypts it and authenticates its sender: `first_contact.pv`
proves that for a 1:1 chat, and the MLS analyses under
[What is not covered](#what-is-not-covered) cover groups. A 1:1 chat is a
closed group of two whose puts carry no signature, so the model covers it
with the group runs.

#### Findings

1. **The app named received media by its first locator.** This is fixed.
   `MessageAttachment.id(of:)` returned the hex of `chunk_locators[0]` as the
   media store id, and `fetchAttachment` skips the download when the store
   already holds that id. ProVerif found this attack on
   `app-shows-only-the-senders-attachment`:
   1. Alice sends a group message with a two-chunk video. Mallory, a member,
      receives the pointer: locators `[l0, l1]` and key `k`.
   2. Mallory seals her own chunk 1 under `k`, with nonce 1 and associated
      data `"pigeon/attachment-chunk/v1" || 1 || 2`, and stores it on the
      group relay as `l1'`.
   3. Mallory sends a message with the pointer `[l0, l1']` and key `k`.
   4. Bob opens Mallory's attachment first. `download` checks both blobs and
      saves the result under the id `hex(l0)`.
   5. Bob opens Alice's attachment. The store already holds `hex(l0)`, so
      `fetchAttachment` marks it stored and Bob sees Mallory's chunk 1 as
      Alice's video.

   The core check always held: `pigeon-core` never opens Mallory's chunk
   under Alice's pointer. `id(of:)` now returns SHA-256 under
   `pigeon/attachment-media-id/v1` over the whole encoded pointer, so the two
   pointers name different media. The `media-id-names-the-first-locator`
   variant puts the old id back, and ProVerif finds the attack again. An
   unfetched entry saved by an earlier build takes the new id when history
   loads. An entry an earlier build already stored keeps its old id, because
   its media is saved under that name. `pigeon-client` and the terminal
   client keep no media cache.
2. **Some checks are redundant in the model.** Removing any one of these
   leaves every property proved:
   - The chunk index and count in the AES-GCM associated data. The ordered
     locators in the pointer already bind each blob to its place.
   - The segment count in the media store's associated data, and the header
     check that the count matches the size. Each one is enough while the
     size is bound.
   - The size in the media store's associated data. The model has no length,
     so it cannot show what the size guards.

   In a group with no dishonest member, the AES-GCM tag alone also keeps
   `reader-opens-only-the-senders-attachment`. The locator check is the one
   that holds against a member who knows the key.

#### Assumptions

- **Two chunks.** Every attachment and every stored media file has two
  chunks. The size, the padding, and the length and padding checks are left
  out. Each chunk plaintext stands for its padded bytes.
- **The relay URL is a hint.** The pointer's relay URL and the card relays a
  1:1 upload tries are left out. The attacker controls delivery anyway.
- **The media store's nonce.** CryptoKit draws a random nonce for each
  segment and keeps it in the box. The model uses one constant nonce, which
  gives the attacker no more than the code does.
- **Replaced capabilities stay.** The model keeps every replaced capability
  and has one replacement. Inactive capabilities in the journal and the
  `activate` step are left out.

#### Not covered

- Availability. The relay can refuse, delete, or withhold blobs, and a
  reader then sees an error. The fetch budget (three per reader), the TTL,
  and the quotas are not modeled.
- What the relay learns: blob sizes, scopes, reader counts, and timing.
- A replayed group put. The transcript has no nonce, so a recorded put can
  store the same blob again after it was deleted, charged to the group.
  The model treats that as allowed, as the code comment says.
- Unauthenticated `put_mailbox`, which lets anyone fill a mailbox's blob
  quota. ADR 0011 accepts this.
- A dishonest sender. The pointer's name, type, dimensions, and thumbnail
  are the sender's claims.
- Replacing a stored media file with an earlier save of the same id, or
  mixing segments of two saves of the same id and size. The media store
  property is per segment, and the id names the file, not its version.

### Message changes and receipts (`message_changes.pv`)

Edits, deletes for everyone, read receipts, and delivery receipts are MLS
application messages in the chat they concern
([ADR 0014](../docs/adr/0014-message-changes-and-presence-ride-in-mls.md)).
The model takes MLS as an authenticated channel per chat that tells the
receiver the sender's credential. It checks what Pigeon adds on top: which root
key a group message names, which conversation a change lands in, and the checks
that the core and the hosts run before a change or a receipt touches history.
The attacker may send in any group and to any member. Every message id is
public, because a group relay sees group ids in the clear and a member can
reuse any id it saw.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `group-message-names-its-sender` | A group message is recorded under the root key and group it names only when that root key's holder sent it on that group's channel. This covers texts, reactions, typing, and receipts. | A member posts as another member, or posts into a group it is not in. |
| `group-change-needs-the-original-sender` | A group edit or delete changes a message only when the message's author sent that change in the same group. | A member rewrites or deletes another member's message. |
| `group-read-receipt-names-reader-and-message` | A group message shows an honest member as a reader only when that member sent a read receipt that names this message and its sender, in the same group. | A member reuses Alice's message id, and Bob's receipt for the copy shows Alice that Bob read her message. |
| `group-delivery-receipt-names-its-sender` | A group delivery receipt counts a member only when that member acknowledged this device's message in the same group. | A member marks a message delivered to someone else. |
| `group-delivery-receipt-counts-only-intended-members` | A group delivery receipt counts a member only when the message was sent to that member. | A member who joined later fills the count, and the message shows "Delivered" while an intended member never got it. |
| `direct-change-needs-the-original-sender` | A 1:1 edit or delete changes a message only when the message's author sent that change to this user, in the app and in the terminal client. | A contact rewrites or deletes your own message on your phone, or edits a message from another chat. |
| `person-change-needs-a-device-of-the-author` | In a chat between people with several devices, an edit or delete changes a message only when a device of the author's own person sent it to this device. A copy from an own device changes only what the user sent. | A contact, or a device of someone else, rewrites or deletes a message that another person sent. |
| `person-group-change-needs-a-device-of-the-author` | In a group whose members are persons, an edit or delete changes a message only when a device of the author's own person sent it in that group. | A member rewrites or deletes what someone else sent, from any device. |
| `direct-read-receipt-comes-from-the-chat` | A 1:1 message shows "read" only when the contact of that chat sent a read receipt that names it. | Another contact marks your message to Bob as read. |
| `direct-delivery-receipt-comes-from-the-recipient` | The core stops resending a 1:1 message only when its recipient acknowledged it. | Another contact acknowledges your message to Bob, and the core stops resending a message that Bob never got. |

Code: `crates/pigeon-core/src/group/engine/creation.rs` (`decrypt_application`),
`crates/pigeon-core/src/group/message/content.rs` (`decode_content`),
`crates/pigeon-core/src/client/transaction/group_messaging/messages.rs` (the receive
match and the acknowledgement loop) and `changes.rs` (`change_event`),
`crates/pigeon-core/src/client/transaction/checkpoint.rs`
(`apply_delivery_acknowledgement`),
`crates/pigeon-core/src/client/transaction/pairwise/applications.rs`
(the `Acknowledgement` branch that clears `pending_outbound`), and
`crates/pigeon-core/src/message_change.rs` (`check_message_change`, which
`crates/pigeon-client/src/change.rs` `check` and the app's `MessageChangeRule.allows`
call). People with several devices: `pairwise/applications.rs`
(`stage_receive_payload`), `crates/pigeon-client/src/client/observed.rs`
(`observed`), `crates/pigeon-client/src/client/history.rs` (`me_in`), and
`crates/pigeon-client/src/history/record.rs` (`original`, `verdict`, `target`). App: `apps/ios/Pigeon/Core/Session/SessionManager+GroupHistory.swift`
(`reduce`), `GroupEventReducer.swift` (`reduceMessage`),
`GroupConversation+Changes.swift` (`applyEdit`, `applyDeletionForEveryone`,
`recordRead`), and `SessionManager+MessageChanges.swift` (`recordEdit`,
`recordDeletion`, `changeableDirectMessage`, `original`, `recordRead`). These decide only for
a message that the client's history does not hold. For the rest, the app shows what
`record.rs` decided. Terminal client: `crates/pigeon-cli/src/history_changes.rs`
(`received_mut`, `apply_edit`, `apply_delete`, `mark_read`).

The model has one honest group member process and one honest 1:1 chat process
for each user. Each sends a message, edits it, deletes it, and runs the
receiving side. The 1:1 receiving side runs both hosts, the app and the
terminal client, over the same history.

A person has any number of honest devices, and each keeps the client's own history.
Which person a device belongs to is taken as given here. `device_list.pv` proves
what that takes, and what a dishonest directory can do to it. In a group of persons,
`group_devices.pv` proves which devices are in it. A device whose person a member
cannot confirm is treated as a member of its own, which `GroupMember` covers.

Edits and deletes share one path in the model, `change(target, what)`. In the
code they share `check_message_change` and differ only in their time window.

Group delivery receipts have two checks that each make the other redundant.
The acknowledgement loop skips receipts for another sender's message, and
`apply_delivery_acknowledgement` compares the ledger's original sender. The
ledger only holds this device's own messages, so either check alone is enough.
Removing both breaks `group-delivery-receipt-names-its-sender`.

#### Findings

1. **No attack on the code.** Every property holds at HEAD. Each variant in
   `mutants.tsv` stands for one check removed, and ProVerif finds the attack it
   guards against.
2. **In 1:1 chats, the shared rule's sender comparison does not protect
   edits. The lookup does.** The app names a received original by the contact
   of the chat it looked in (`original` returns `contact.id`). The terminal
   client calls `check` with `from` as both sender and changer. So in both
   hosts, the comparison passes for any change from the chat's contact. What
   keeps a contact off your messages is that `changeableDirectMessage` and
   `received_mut` look only in that contact's chat. In the app, the rule then
   refuses your own messages, because `original` names them by your root key.
   In the terminal client, `received_mut` skips them (`!entry.mine`). The
   variants `app-change-any-chat` and `terminal-change-any-chat` show what a
   wider lookup would allow. `docs/SECURITY_MODEL.md` §5.10 says the changer
   must equal the original's authenticated sender. That still holds, but the
   lookup scope carries it in 1:1 chats, not `check_message_change`. A
   `pigeon-client` host that keeps one store for every chat must record each
   original's real sender and pass it to `change::check`.
3. **Some checks are redundant in the model.** Removing any one of these
   leaves every property proved:
   - The original-sender check in `apply_delivery_acknowledgement`, and the
     acknowledgement loop's skip of other senders' messages. Each covers the
     other.
   - `recordRead`'s `senderIdentity != reader`. MLS never hands a member its
     own messages, so a reader never names itself.
   - The `mine` check in 1:1 `recordRead` and `mark_read`. A
     contact's receipt for its own message changes nothing that the property
     covers.
4. **One check is redundant in the code but not in the model.** `recordRead`'s
   `mine` check guards `group-read-receipt-names-reader-and-message` in the
   model, because the model keeps duplicate ids. The app's `reduceMessage`
   drops a message whose id the conversation already holds. A device holds its
   own message before anyone can copy the id. So in the app, a copied id never
   reaches the history next to the original, and the `mine` check is defense
   in depth. The model has no variant for it.

#### Assumptions

- **MLS is an authenticated channel.** A table per group carries each
  message with its sender's credential (the member id), and only the holder of
  a root key can send under its member id. A table per pair of members carries
  1:1 messages, and the receiver learns the sender's member id.
  `first_contact.pv` proves that binding for 1:1 chats. MLS's own analyses
  cover the rest.
- **OpenMLS never hands a member its own messages.** The model makes this
  explicit with one `if`.
- **Membership is open.** The attacker may send in any group. A real member
  can only send in the groups that admitted it, so the model allows more than
  the code does. Who belongs to a group is `group_capability.pv`'s and MLS's
  concern.
- **History keeps duplicates.** The app and the terminal client drop a second
  message with an id they already hold in that chat. The model keeps both,
  which allows more than the code does. `get` may return either entry, which
  covers the app's `firstIndex`.
- **Ids are not transformed.** `ChatMessage.historyID` hashes a non-UUID application
  id under `pigeon.direct-history-id.v1` with the sender's member id. A sender
  can always pick a UUID, which the app uses as is, so the model uses each id
  as sent.

#### Not covered

- The edit window (15 minutes), the delete window (24 hours), "already
  deleted", and the empty-text rule. These need a clock or mutable state, and
  they are a pure local function. `pigeon-core` tests them.
- Trust levels, directory-vouched contacts, and safety numbers. They are local
  state, not a protocol. A `DirectoryVouched` contact comes from a card that
  the host passes to `add_vouched_contact`. `TrustLevel::raised_to` only
  raises a level. `bind` adds a new contact when a directory names a new
  member id for an account, and never edits the old one. `mark_verified` is
  the only path to `VerifiedInPerson`. The host calls it after the user
  compares safety numbers, and the code cannot check that the comparison
  happened. The safety number is a deterministic function of the two member
  ids (5,200 rounds of SHA-512 under `pigeon.safety-number.v2`). So comparing
  it is comparing member ids, and `first_contact.pv` proves that a chat is
  bound to the member id on the card. A contact record is keyed by member id
  and holds no key that a directory could swap.
- Typing and reactions beyond who sent them. `group-message-names-its-sender`
  covers the sender. What a host does with them, such as ignoring a reaction
  to a deleted message, is local state.
- Blocking ([ADR 0015](../docs/adr/0015-blocking-reaches-into-groups.md)). It
  filters what a device sends and shows. It does not change which sender a
  change is checked against.
- The outer message id on a group ciphertext. `decode_content` requires it to
  match the id inside, and every event uses the inside one.
- Event ids (`pigeon.direct-application.event.v2`) and the core's duplicate
  checks. They make redelivery idempotent and do not decide who may change
  what.
- The terminal client's `mark_delivered` and the app's delivery display. The
  model covers the core's decision to stop resending.
- Relay delivery classes (`QUIET`, `LIVE`) and what the relay learns from them.

### Group registration, admission, coordinator receipts, and recovery (`group_coordination.pv`)

`group_capability.pv` checks what a capability may do once it is
authenticated. This model checks the steps around it. An admin registers the
group's capability set on its relay and pays a proof of work for a new
coordination id. The relay's coordinator orders the group's MLS commits with
signed receipts. When the coordinator is down, a majority of the non-owner
admins can move the group to a replacement coordinator
([ADR 0009](../docs/adr/0009-replaced-capabilities-read-the-coordinator-log-for-a-bounded-time.md),
[SECURITY_MODEL.md §5.8](../docs/SECURITY_MODEL.md)). The relay is honest in
the registration part. In the receipt part the attacker also runs any number
of coordinators of its own and its own groups on the honest relay. In the
recovery part it holds one of three non-owner admins and one plain member.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `relay-registers-only-what-its-signer-signed` | An honest relay registers a capability set under a key only if that key's holder signed that exact coordination id, generation, permanent controller, and set. | Someone registers a capability set in an admin's name that the admin never signed. |
| `coordination-id-registered-by-its-admin` (known gap) | Expected to fail. The first registration of a coordination id wins, whoever signs it. | See the findings in this section. |
| `relay-admits-a-new-group-only-for-work-on-it` | The relay admits a new group only after proof of work over its own fresh nonce and that group's registration. | One proof of work, or work done before the relay's challenge, pays for many registrations. |
| `member-accepts-only-the-coordinators-order` | A member of a group bound to the honest coordinator accepts a candidate at a sequence only if that coordinator ordered it there for that group. | A network attacker, or the owner of another group on the same relay, puts a commit at a position the coordinator never gave it, so members apply commits in different orders. |
| `accepted-receipt-extends-the-members-chain` | With any coordinator, honest or not, each receipt a member accepts extends the receipt that member accepted before it, or the one that member started at. | A coordinator shows two members different histories that end at the same receipt head, so the receipt head in a recovery proposal no longer pins one history. |
| `member-skips-no-change` | With any coordinator, each change a member takes is the first, the one after a change they took, or the one after the place they started at. | A relay leaves out a change that has expired or that it hides, and the member goes on without it. |
| `member-starts-where-its-adder-says` | A member starts at a later place only if whoever made their Welcome named that place in it. | The relay, or another contact, picks where a new member starts, and so which changes they never hear of. |
| `recovery-needs-an-honest-admins-endorsement` | A member applies a recovery only if an honest eligible admin endorsed that exact replacement for the member's own view of the group: epoch, policy, roster, and receipt head. | A non-admin, a removed admin, one malicious admin, or a stale view moves the group to a coordinator of the attacker's choice. |
| `recovery-of-persons-needs-an-honest-admins-endorsement` | The same in a version 5 group, where the devices of one admin are one endorsement. | One malicious admin with two devices moves the group alone. |
| `nobody-registers-as-the-unheld-controller` | No registration is signed by a version 5 group's permanent controller. | Someone can do what only the permanent controller may, which is to close the group. |

Code: `crates/pigeon-relay/src/group/protocol.rs` (`verify_registration`,
`registration_transcript`, `verify_admission_solution`), the `Register` arm
of `crates/pigeon-relay/src/group/connection/session.rs`,
`crates/pigeon-relay/src/group/store/registration.rs` (`register_at`,
`matches_registration`), `crates/pigeon-relay/src/coordinator/store.rs` (`submit`),
`crates/pigeon-core/src/group/relay.rs` (`GroupRelayRegistration::create`),
`crates/pigeon-client/src/group_relay/admission.rs` (`solve`),
`crates/pigeon-core/src/group/coordinator.rs` (`CoordinatorReceipt::verify`,
`receipt_hash`, `CoordinatorChain::accept`, `coordinator_receipt_transcript`),
`crates/pigeon-core/src/client/transaction/group_policy/coordinator.rs`
(`stage_apply_group_coordinator`),
`crates/pigeon-core/src/group/engine/creation.rs` (`stage_commit`,
`join_welcome_from`),
`crates/pigeon-core/src/group/recovery.rs`
(`RecoveryProposal::verify_context`, `RecoveryEndorsement::sign` and
`verify`, `RecoveryCertificate::new` and `verify`),
`crates/pigeon-core/src/client/transaction/group_recovery.rs`
(`stage_apply_group_recovery_proposal`, `try_finalize_group_recovery`,
`stage_recover_group`), `crates/pigeon-core/src/group/policy/state.rs`
(`can_endorse_recovery`), `crates/pigeon-core/src/group/policy/transitions.rs`
(`validate_invariants`), and `crates/pigeon-core/src/identity/group/material.rs`
(`GroupMemberKeys::verify`).

The coordinator is trusted for ordering only. One relay key signs receipts
for every group on that relay. A group binds that key when it is created,
and `pigeon-client`'s `coordinator_key` asks the relay for it anonymously. So
the coordinator is honest only if the relay was honest when the group was
created. A dishonest coordinator can sign two receipts for one sequence and
show each to different members. `accepted-receipt-extends-the-members-chain`
is what holds then: once two members' histories split, they never again
share a receipt head. A member that sees both branches freezes its chain,
which the model leaves out.

The member's adder is honest in the receipt part, and the client requires that
adder to be an admin of the group. A dishonest adder could name a wrong place,
but it also makes the Welcome, which is the member's whole view of the group.
MLS signs the GroupInfo that carries the place and encrypts it to the new
member. The model keeps the signature and leaves the encryption out. The
attacker picks the place that the adder names, so the model does not show that
the coordinator ordered that change. A core test does. The model leaves out the
warning that a member gets when the next change is gone.

Some domain strings carry no claim of their own:

- `pigeon.relay.group.capability.v1` names each capability. The relay checks
  the key stored with an id, not how the id was derived.
- `pigeon.relay.group.capability-set.v1` hashes the replacement set into a
  recovery proposal. `verify_context` recomputes it from inputs the proposal
  already binds: the policy hash, the roster hash, the base epoch, and the
  replacement coordination id. It adds no binding.
- `pigeon.group.roster.v1` feeds capability ids and the proposal. The policy
  hash already covers the roster.

`pigeon.identity.group-member-keys.v2` does carry a claim: an endorsement
counts for an admin only under the recovery key that admin's root key bound
for this group. The `no-member-keys-check` variant shows it.

#### Findings

1. **A plain member can block a recovery by registering its coordination id
   first.** ProVerif finds this trace on
   `coordination-id-registered-by-its-admin`:
   1. An admin starts a recovery in a group with another eligible admin.
      `stage_begin_group_recovery` sends the proposal, which names the
      replacement coordination id, to the whole group as an MLS application
      message. Every member can read it.
   2. Mallory, a plain member, connects to the replacement relay and sends
      `register` for that coordination id. Her capability set holds her own
      key as a controller, and she signs it. `verify_registration` accepts
      it, she solves the admission challenge, and `register_at` stores it.
   3. The admins reach quorum. `stage_recover_group` sends their
      registration for the same coordination id. `register_at` finds a
      stored group whose registration does not match and refuses it with
      `AlreadyRegistered`.

   The admins can't authenticate on the replacement relay, so the recovery
   commit is never ordered and the recovery stalls. The admin who finalized
   keeps it as a pending mutation, which the core clears only when a
   coordinator, the old one included, orders a candidate for the group. While it is pending, that
   admin can't start another recovery. Another admin can, and Mallory can
   register that proposal's coordination id too. This is denial of service
   only: members derive their capability ids from the policy, so Mallory's
   set gives her no access to the group's traffic. The relay can't tell
   which registration is genuine, because registration is first come and
   needs no account. Not replayed against the code with a test; each step
   was read in the code at HEAD.
2. **Recovery doesn't need an outage or a person's approval.** Any admin can
   propose any replacement relay and coordinator.
   `stage_apply_group_recovery_proposal` endorses it automatically when it
   matches the endorser's view of the group. So one malicious admin can move
   the group's ordering to a coordinator it runs while the honest non-owner
   admins' devices are online. The majority rule checks that the endorsers
   share one view of the group. It does not check that their users agreed.
   The coordinator is trusted for ordering only, so this gives the admin the
   power to delay, drop, or fork commits, not to read content.
3. **Some checks are redundant in the model.** Removing any one of these
   checks leaves every result unchanged:
   - The `can_control` filter on the registration signer in
     `verify_registration`. Anyone may register a new coordination id with
     their own key as a controller, and honest keys sign only their own
     registrations.
   - The `expected_digest == digest` check in the `Register` arm, and the
     registration hash inside `verify_admission_solution`. Each one alone
     binds the work to the registration. Removing both breaks
     `relay-admits-a-new-group-only-for-work-on-it`.
   - The sequence check in `CoordinatorChain::accept`. The receipt hash
     commits to the sequence, so the prior-hash check alone keeps the chain.
     The code still uses the sequence to find forks and repeated receipts.
   - `can_endorse_recovery` in `RecoveryEndorsement::verify` repeats the
     `eligible.contains` check in `RecoveryCertificate::verify`.

#### Assumptions

- A capability set has two entries, each an id, a key, and `can_control`.
  Every honest set in the model has two entries. The relay checks each entry
  the same way, so a longer set adds no new behavior.
- A capability id keeps only the coordination id and the key. The epoch,
  revision, and roster hash are left out.
- The proof of work is a private function that only the `Solver` process
  computes, once per event `Worked`. The model says where work is bound. It
  does not say how much work a solution costs.
- The honest coordinator signs any sequence and prior hash for any
  coordination id. This allows more than its log does, so a proof still
  covers it.
- A member's chain state lives on a private channel. ProVerif may reuse an
  old state, which also allows more than the code does.
- A recovery proposal's context (base epoch, policy revision and hash, roster
  hash, receipt head) is one name per view of the group. The replacement
  relay URL, coordination id, coordinator key, and capability-set hash are
  one term. The roster has three non-owner admins, so a strict majority is
  two. A certificate with three valid endorsements contains one with two,
  so the model checks certificates with two endorsements.
- The roster entry that names an endorser's recovery key comes from the
  network, as it does for a member who joined through a malicious admin's
  Welcome. The roles (who is an admin) are fixed.

#### Not covered

- Capability replacement and revocation authority at the relay:
  `replace_capabilities` requires a current controller, the expected
  generation, and the same permanent controller, and `revoke_group` requires
  the permanent controller. `group_capability.pv` covers only the
  current-set gate.
- Re-registering a group an operator reclaimed (`reclaim_empty_group`).
  `register_at` checks that the registration names the same permanent
  controller key, not that the key's holder signed it.
- Inactive groups and their reactivation, leases, TTLs, capacity limits, the
  60-second challenge expiry, the difficulty, and registration rate limits.
- Fork detection and the frozen chain, the 256-receipt window, candidates
  that fail MLS or policy validation, and `claimed_base_epoch`, which MLS
  binds by itself.
- The recovery's MLS commit (`merge_recovery_candidate`), a group whose only
  eligible endorser is the owner, rosters of other sizes, and dissolution.

### Sealed sender (`sealed_sender.pv`, `sealed_sender_unlinkable.pv`)

A 1:1 chat message to a peer that has said it opens sealed messages is the
MLS message wrapped in AES-256-GCM under the chat's MLS exporter secret for
`pigeon.pairwise-seal.v1`, bound to the recipient's mailbox. The envelope's
sender field is zero. The receiver tries each chat's key and accepts the
message inside only if it names that chat
([ADR 0016](../docs/adr/0016-one-to-one-messages-are-sealed-to-the-recipient.md)).
The attacker runs every relay and holds a chat with each honest user, so it
can seal messages to that user. Users are current, which advertise and seal,
or older, which do neither.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `seal-key-stays-secret` | The seal key of a chat between two honest users stays secret. | A relay opens sealed messages and reads which chat each belongs to. |
| `sealed-message-opens-only-in-its-recipients-mailbox` | A sealed message in an honest chat opens only in the mailbox it was sealed for, as the MLS message the sender sealed. | A relay sends a user's own sealed message back to them, or moves one between mailboxes. |
| `receiver-names-the-chats-sender` | A message received in an honest chat, sealed or not, was sent by the chat's peer. | Sealing lets someone other than the peer speak in the chat. |
| `user-seals-only-to-a-peer-that-accepts` | A user seals only to a peer that said so inside MLS. | A relay makes a user seal to an older peer that cannot open the message. |
| `relay-cannot-tell-which-chat-sent-a-sealed-message` | A relay that knows every mailbox and both chats' group ids cannot tell whether a sealed message to Bob came from Alice's chat or Carol's. This is diff-equivalence. | A relay links the two people in a chat from the messages between them. |
| `first-contact-reveals-the-chat` (gap) | The group id of an honest chat reaches the attacker. | Not prevented: the messages before the peer's first payload arrives are unsealed. |

Code: `crates/pigeon-core/src/pairwise/seal.rs` (`seal_key`, `seal`, `open`,
`associated_data`), `crates/pigeon-core/src/client/transaction/pairwise/outbound.rs`
(`encrypted_item`), `crates/pigeon-core/src/client/transaction/pairwise/inbound.rs`
(`stage_receive_sealed`, `stage_receive_message`, `reset_seal`), and
`crates/pigeon-mesh/src/envelope.rs` (`SessionEnvelope::anonymous`).

ProVerif never reports diff-equivalence as false, because a biprocess trace
need not break observational equivalence. `scripts/verify-protocols.sh`
counts an equivalence query as broken when ProVerif reconstructs a trace, and
`sealed_sender_unlinkable.pv` turns trace reconstruction on.

#### Assumptions

- **MLS is symmetric authenticated encryption** under the chat secret, with
  the group id in the clear. `first_contact.pv` covers how the secret is
  agreed.
- **The exporter is a random function** of the chat secret.

#### Not covered

- IP addresses, timing, and size. A relay that sees one connection sign in to
  a mailbox and deposit a sealed message links the two. Padding, cover
  traffic, and Tor are not implemented.
- How the recipient reacts. The unlinkability model does not let the
  attacker watch Bob's replies or receipts.
- Groups, whose group relay authenticates each member's capability and so
  names the sender to the relay.

### Device lists (`device_list.pv`)

A host's directory signs the list of each account's devices, and a client works
out who a person is from the list and from what each device says about itself
([ADR 0018](../docs/adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)).
The attacker owns accounts of its own and may list anyone's device under them. It
also holds the signing key of a second directory, which clients may pin.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `client-accepts-only-lists-its-directory-signed` | Every list a client accepts under an honest directory's key is one that directory published, whole. | The network adds a device to someone's account. |
| `list-never-gives-way-to-an-older-one` | A list replaces the one held only if its version is higher, whoever signed it. | A removed device returns on a replayed list. |
| `device-joins-only-an-account-it-named` | An honest device speaks for an account only if it named that account itself, even under a dishonest directory. | Mallory lists Bob's phone as her own, and Bob's messages count as Mallory's. |
| `device-joins-only-an-account-that-lists-it` | A device speaks for an account only if the honest directory lists it there, even if the device is dishonest. | Mallory's phone says "I am Bob" and is believed. |
| `device-shows-only-payloads-for-its-account` | A device shows a payload only if it names no other account as its recipient. | Bob's phone shows messages that were meant for Mallory. |
| `honest-directory-adds-only-the-owners-devices` | Under an honest directory, a device speaks for a user's account only if that user added it while signed in. | Someone who is not signed in joins the account. |
| `only-an-older-device-rejects` | A client counts a rejection only from the older of two devices, whoever signed the list. | A device that a dishonest directory adds rejects the real ones. |
| `rejection-is-the-users-own` | A rejection counted from an honest device is one that device sent, and the device named the account. | The network, or another contact, removes someone's new phone from their chats. |
| `list-under-the-next-key-is-the-directorys` | After a client stops trusting a key, the list that takes the place of the one held is still one the honest directory published, whole. | Recovery from a stolen key opens the way for anyone's list. |
| `copy-comes-from-a-device-the-owner-added` | Under an honest directory, a message shown as sent by this device's own user came from a device that user added while signed in. | A contact writes a message that shows as the user's own. |
| `copy-is-what-an-own-device-sent` | A copy from an honest own device is shown in the conversation, and with the text, that the device sent. | A copy moves to another conversation. |
| `any-directory-adds-only-the-owners-devices` (known gap) | Expected to fail. It is the property above without the honest directory. | See the finding below. |

Code: `crates/pigeon-core/src/directory/list.rs` (`PinnedDirectory::verify`,
`transcript`), `crates/pigeon-core/src/directory/person.rs`
(`ListedPerson::replace`, `Person::speaks_through`), and
`crates/pigeon-core/src/client/transaction/persons/`
(`stage_set_own_account`, `stage_apply_device_list`, `stage_take_list`,
`stage_peer_rejection`, `person_header`, `stage_receive_header`), and
`crates/pigeon-core/src/client/transaction/pairwise/applications.rs`
(`stage_receive_application`).

A client in the model applies one list and then another. That stands for every
step of its life, because each application compares only with the one list held.
A third step takes a list held under a key that is no longer pinned, and one
signed by the pinned key. `list-never-gives-way-to-an-older-one` covers the first
two steps. Under a dropped key the held version means nothing, so the new list
takes over whatever its version is.

#### Findings

**A dishonest directory can add a device.** ProVerif finds the attack on
`any-directory-adds-only-the-owners-devices`. Whoever holds the signing key
signs a list with their own device on it, and the device names the account. ADR
0018 accepts this gap, because the user takes no step to add a device.
[SECURITY_MODEL.md §4](../docs/SECURITY_MODEL.md) states it. The device can't be
someone else's honest one, which `device-joins-only-an-account-it-named` shows.

#### Assumptions

- The chat that carries a payload authenticates its sender. `first_contact.pv`
  proves this.
- The directory's key signs nothing that starts with `pigeon.device-list.v1`
  except lists. The model lets it sign any other statement.

#### Not covered

- How a client works out which device is older, and what a rejection does when
  its sender leaves the list. `crates/pigeon-core/tests/persons.rs` tests these
  rules. The model takes the order from the list.
- Two lists with one version, the bounds on a list, and a second pinned key.
  `persons.rs` and `device_lists.rs` test them.
- A directory that withholds a list, or shows two clients different ones. A
  payload names the lists its sender holds, and the receiver raises
  `DirectoryConflict` or asks for the newer list. `person_changes.rs` tests it.
- A device that was never told its account. It shows a payload for any.

### Groups of persons (`group_devices.pv`)

In a version 5 group each member checks every change of a person's devices
itself, whoever commits it. The attacker is an admin of the group, so it commits
whatever it likes. It also holds the signing key of a second directory, which
members may pin.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `device-enters-a-group-only-as-its-directory-lists-it` | A member lets a device in as part of a person only if the honest directory that member pinned lists it there. | An admin adds a phone of their own as one of Bob's. |
| `device-enters-only-a-group-it-agreed-to-join` | An honest device enters only a group it signed join material for, and only as the account it named, even under a dishonest directory. | Bob's phone turns up in a group as one of Mallory's. |
| `person-gains-only-devices-their-owner-added` | Under an honest directory, a user's person gains only devices that user added while signed in. | Someone who is not signed in reads the user's groups. |
| `device-leaves-only-by-a-list-that-drops-it` | A device leaves with a list only if the honest directory published that list, whole, and it does not name the device. | An admin drops Bob's phone and says his list did. |
| `group-never-goes-back-to-an-older-list` | While a person is in the group, a list that a commit carries is never older than the one the group follows. | A removed device returns on a replayed list. |
| `only-an-older-device-rejects-in-a-group` | A device leaves as rejected only on the word of an older device of the same person. | A device that a dishonest directory adds puts the real ones out. |
| `group-rejection-is-the-users-own` | A rejection from an honest device is one it signed, for that device and that group. | An admin invents a rejection, or reuses one from another group. |

Code: `crates/pigeon-core/src/group/evidence.rs`,
`crates/pigeon-core/src/group/policy/persons.rs` (`add`, `follow`, `check_trust`),
`crates/pigeon-core/src/group/policy/context.rs` (`require_claimed_accounts`),
`crates/pigeon-core/src/client/transaction/group_devices/`, and
`crates/pigeon-core/src/client/transaction/group_policy/held.rs`.

The model takes from MLS that all members see the same commit and that a leaf
belongs to its root key. A list under a key that takes the place of another may
start its versions over, as in `device_list.pv`; this model follows one key. It
also follows a person who stays in the group: once removed, their list version is
forgotten, so adding them again may use an older list. It does not check that a
held group ends its wait, that a version 4 group ignores the evidence, that
requests are bounded, or who may add a device back after a removal. Tests in
`crates/pigeon-core/tests/group_held.rs`, `group_persons.rs`,
`group_devices.rs`, and `group_person_rejoin.rs` cover all but the first.

### Lost admins (`lost_admins.pv`)

When the admins of a version 5 group have no device left, any member may commit the
removal of their devices, and the group moves to another mailbox. The attacker is
the relay, any member, and whoever holds a lost device. It also holds the signing key
of a second directory.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `admins-leave-without-one-only-by-lists-that-drop-them` | Admin devices leave this way only if the honest directory published a list for each admin person, and none of the lists names any of the devices. | A member removes an admin who still has a phone. |
| `admins-leave-without-one-only-by-newer-lists` | Each of those lists is newer than the one the group follows. | A replayed list from before a device was added removes it. |
| `a-lost-device-does-not-commit-the-takeover` | None of the removed devices commits it. | A lost phone moves the group itself. |
| `nothing-is-followed-in-the-mailbox-a-group-left` | After the move, a member follows no order of the old mailbox and no commit by a removed device. | A lost phone goes on changing the group. |
| `a-member-adds-a-device-back-only-after-its-admins-are-gone` | A returning device takes a Welcome from a member who is no admin only if the honest directory took the admin device it knew off the account since the group last followed a list: a newer list lacks the device, or says it was added later. | A member who is no admin puts a returning device in a group of their own. |

Code: `crates/pigeon-core/src/group/policy/without_admins.rs`,
`crates/pigeon-core/src/client/transaction/group_devices/moving.rs`, and
`group_readmission.rs` (`readmits_without_admins`).

The model has two admins with one device each. It takes from MLS that all members see the
same commit, and who made it. It does not check the relay's
registration, which `group_coordination.pv` covers, that a crash leaves the group
whole, or that two members who race end up in one mailbox. Its returning device knew one
admin device and takes that device's gone or listed-again state from one list. The model
leaves out how it knows the member who adds it, and that a Welcome it can't check yet
is kept and tried again. Tests in `group_lost_admins.rs` and
`group_lost_admins_after.rs` in `crates/pigeon-core`, and `group_lost_admins.rs` in
`crates/pigeon-e2e`, cover those. It does not limit the member who can shut others out at the relay while no admin device is
in ([Security model](../docs/SECURITY_MODEL.md)).

### Sealed history (`sealed_history.pv`, `sealed_history_names.pv`)

A person's devices write each message and edit as a sealed entry and take in what
the others wrote ([ADR 0018](../docs/adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md),
[design](../docs/design/multi-device-history.md)). The attacker is the store and the
network. It also chats with the person under names of its own. Some people in the
model removed a device, and the attacker has that device's history key.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `store-learns-no-text` | A store never learns the text of an entry it holds. | iCloud, or a host's server, reads a user's messages. |
| `removed-device-reads-nothing-under-the-new-key` | A removed device that has only the old key never learns a text written under the new one. | A lost phone goes on reading. |
| `removed-device-still-in-the-keychain-reads-on` (known gap) | Expected to fail. It is the property above for a device that still gets the synced key. | See the findings below. |
| `entry-opens-only-under-its-own-name` | An entry opens only under the name and key id that one of the person's devices wrote it with. | A store puts one message in another's place, or invents one. |
| `imported-message-is-one-its-sender-sent` | A message that a device takes in under a key only the person has is one that its sender sent to that person, unchanged. | A store, or another contact, puts words in someone's mouth. |
| `old-key-holder-writes-no-message` (known gap) | Expected to fail. It is the property above for a key that a removed device has. | See the findings below. |
| `imported-edit-is-the-senders-own` | An imported edit changes a message only if the message's own sender made that edit. The property holds even if the device that recorded the edit skipped the check. | Mallory edits Alice's message on a person's new device. |
| `store-cannot-tell-which-message-an-entry-is` | A store that knows the ids of two messages cannot tell which of them an entry holds. | A group relay's operator matches a user's history with the group's traffic. |

Code: `crates/pigeon-client/src/history/key.rs` (`EntryKeys::derive`, `mac`,
`encrypt`, `decrypt`), `crates/pigeon-client/src/history/seal.rs`
(`EntryKeys::name`, `seal`, `open`, `associated_data`),
`crates/pigeon-client/src/history/fact.rs` (`MessageRef::fact_id`,
`HistoryFact::id`, `may_change`), `crates/pigeon-client/src/history/intake.rs`
(`import_one`), `crates/pigeon-client/src/history/merge.rs` (`apply_new`), and
`crates/pigeon-client/src/client/history.rs` and `observed.rs` (`observe`,
`direct`, `record`).

#### Findings

1. **A removed device that still gets the synced key reads on.** ProVerif finds the
   attack on `removed-device-still-in-the-keychain-reads-on`. A new history key goes
   to every device in the user's iCloud Keychain. ADR 0018 accepts this gap. The
   app must tell the user to remove the device from their Apple Account.
2. **Whoever has a key can write under it.** ProVerif finds the attack on
   `old-key-holder-writes-no-message`. A removed device that can still write to the
   store seals an invented message under the old key, and the person's devices take
   it in. Entries name no writer, so they cannot tell. An import never changes the
   text of a message that a device received itself, which the Rust tests check.
3. **The name check after opening is redundant in the model.** `import_one` compares
   the entry's name with the fact inside. The associated data already binds the
   name, so removing the check leaves every property proved. It guards against a
   mistake in a device that writes.

#### Assumptions

- The history key reaches the person's own devices and nobody else, except where
  the model gives it away. How it travels is a later unit's model.
- MLS authenticates the sender of each message. `first_contact.pv` proves this for
  1:1 chats.

#### Not covered

- Withholding and rollback. The model has no property that an entry is current. A
  store can hide a deletion from a new device, or return an old read mark.
- That a deletion wins and that devices agree. ProVerif cannot say that something
  is absent. `crates/pigeon-client/src/history/tests/schedules.rs` runs random
  schedules of several devices.
- Attachments in history. They use the chunk format that `attachments.pv` covers,
  under a fresh key.
- The time limits on edits and deletions, sizes, counts, and times. The Rust tests
  `history/tests/late.rs` and `late_schedules.rs` check the time limits.
- The database on the device, which uses the same sealing under a key that never
  leaves it.

### Approving a device for old messages (`device_approval.pv`)

A new device asks an older one for old messages. Both show a code, and the person
approves the device whose prompt has the code that is on the new screen
([ADR 0018](../docs/adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md),
[design](../docs/design/multi-device-history.md)). The attacker is the network, the
relay, and the directory. It lists any device as the person's, older or newer than
the real ones, and sees every code as soon as a screen shows it.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `person-approves-only-a-device-they-hold` | A person who approves only when the codes match approves a device in front of them, whatever else the directory lists. | A device that a hostile server added shows the matching code. |
| `old-messages-go-only-to-the-approved-device` | An older device gives an old message only to the one device that its person approved on it. | An approval counts for a device swapped in or added beside the real one, or messages leave before any approval. |
| `old-messages-stay-secret` | Nobody but the two devices learns an old message. | The server reads years of messages by listing a device. |
| `new-device-takes-what-its-older-device-gave` | What a new device takes from an older device of the same person, that device gave it. | The relay, or another device, replaces what is on the way. |
| `only-the-persons-devices-give-old-messages` (known gap) | Expected to fail. It says that a new device takes old messages from the person's own devices only. | See the finding below. |

Code: `crates/pigeon-client/src/client/device_code.rs` (`commitment`, `code`) and
`crates/pigeon-client/src/client/approval/` (`handshake.rs` `start_over`, `say_hello`, `hear_hello`, `hear_challenge`,
`hear_reveal`; `mod.rs` `pending_approvals`, `history_codes`, `approve_history`;
`transfer.rs` `next_upload`, `tell_of_bundles`, `hear_bundle`, `fetched`).

#### Findings

1. **A device that the directory calls older can give a new one false messages.**
   ProVerif finds the attack on `only-the-persons-devices-give-old-messages`. The new
   device asks every device that is listed as older, and nobody approves on the
   new one. It marks what it took as received from that device, and such messages
   never change what it got itself, which the Rust tests check.
2. **The order of the messages carries the proof.** A code has 39 bits, so the model
   lets whoever knows the rest of a code pick a nonce that gives any code. The new
   device commits first and opens its commitment for one challenge only. Without
   either rule ProVerif finds a device that shows the code of another.

#### Assumptions

- The person compares the codes, and the new device is in front of them.
- The person's two devices are honest.
- A 1:1 MLS chat is secret and authentic, as `first_contact.pv` proves.

#### Not covered

- A blind guess, which is right once in 2^39 tries, and the limit of five tries a day on each side.
- A person who approves without comparing the codes.
- That a device which leaves the list, or that an older device rejected, gets nothing
  more, and that being listed again needs a new approval. The model's lists never
  change. The Rust tests in `crates/pigeon-client/src/client/tests/approval.rs` and
  `approval_sync.rs` cover both.
- The relay's blobs, which `attachments.pv` covers, the numbering of the bundles,
  and resuming after a restart.
- What is left out: ephemeral chats, deleted messages, and the history key. The Rust
  tests cover these.
- The person id, which the code also names.

### Recovery key (`recovery_backup.pv`)

A person's devices seal their history keys to a recovery key that the person wrote down
([design](../docs/design/multi-device-history.md#recovery-key)). The attacker is the
store, the app's account server, and the network. It knows the public half. Some people
removed a device, and the attacker has its history key and the MAC key. Others replaced a
recovery key that the attacker has.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `backup-store-learns-no-text` | The store never learns a text from the backup it holds. | Whoever runs the storage reads a user's messages. |
| `removed-device-reads-nothing-in-a-later-backup` | A removed device never learns a text written under the key that the others made when it left. | A lost phone reads on through the backup. |
| `text-after-a-restore-stays-secret` | Nobody else learns what a restored device writes, whatever backup it was given. | A planted history key opens a user's next messages. |
| `replaced-recovery-key-opens-nothing-sealed-later` | Someone with a replaced recovery key learns no text that a device seals after it made the replacement or heard of it. | A stolen note keeps opening the backup. |
| `device-that-has-not-heard-seals-to-the-old-key` (known gap) | Expected to fail. It is the property above for a device that has not heard of the replacement. | See the findings below. |
| `restored-key-is-one-an-own-device-sealed` | A history key that a restore takes was sealed by one of the person's devices to that recovery key. | A store swaps in a backup of its own. |
| `removed-device-plants-no-key` (known gap) | Expected to fail. It is the property above when a removed device has the MAC key. | See the findings below. |
| `only-an-own-device-closes-a-recovery-key` | A device believes that a recovery key was closed only if one of the person's devices said so. | A store ends the backup unseen. |

Code: `crates/pigeon-client/src/history/recovery/key.rs` (`RecoveryKey::keypair`,
`setup`), `recovery/setup.rs` (`Setup::seal_copy`, `seal_notice`, `read`, `notice`,
`open`), `recovery/state.rs` (`Merge::settle_recovery`, `confirm_recovery_key`),
`recovery/steps.rs` (`keep_recovery_copy`, `close_recovery_keys`, `make_wanted_key`,
`restore_backup`), and `crates/pigeon-core/src/identity/backup.rs` (`BackupKeypair`,
`seal_to_backup`).

#### Findings

1. **A device that has not heard of a replacement seals to the old key.** ProVerif finds
   the attack on `device-that-has-not-heard-seals-to-the-old-key`. A device learns of a
   replacement at its next sync, and a store can hide the notice.
2. **A removed device can plant a key.** ProVerif finds the attack on
   `removed-device-plants-no-key`. It knows the MAC key, so with write access to the store
   it can add a copy, and false messages under the key inside. A holder of a history key
   can do the same to sealed history. A restored device reads those messages, and writes
   its own under a key that it made.

#### Not covered

- Rollback and withholding. The date a user sees comes from the copies. The model has no
  property that they are current.
- What a replaced key still opens: everything that was sealed before.
- The check characters, the order of steps in a sync, and crashes.
  `history/tests/recovery*.rs` cover them, with random schedules of several devices.
- Entries, deletions, and imports, which `sealed_history.pv` describes.

### Linked devices (`linked_devices.pv`)

A person's devices link and remove each other, and tell contacts in their 1:1 chats
([ADR 0023](../docs/adr/0023-linked-devices-vouch-for-each-other.md),
[design](../docs/design/linked-devices.md)). The attacker is the network, every relay,
every contact, and every other person. It may steal any device of an honest person,
also one that was removed.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `only-a-device-the-user-confirmed-joins` | A contact counts a device as the person's only if the user confirmed it on the device that linked it, or that device was stolen. | A relay or a contact adds a device and reads the messages. |
| `device-joins-only-a-person-it-agreed-to` | An honest device counts as part of a person only if it agreed to join that person. | Bob's phone turns up as one of Mallory's. |
| `only-the-persons-devices-remove-one` | A device is removed only by a device of the same person, or once one of them was stolen. | A contact cuts someone off from their own chats. |
| `removed-device-links-nobody` | After a removal, a contact counts a further device only if the user confirmed it on the device that is left, or chose to keep it. This holds if a thief has the removed device. | A thief links another device before or after losing the first. |
| `removed-device-never-comes-back` | No link makes a removed device count again. | A replayed link brings a stolen phone back. |
| `removed-device-is-not-believed` | A contact who heard of a removal takes nothing from that device about the person. | A thief removes the user's devices in return. |
| `linked-person-is-no-directory-account` | No directory's account has the id of a linked person. | A directory takes a person over, or a linked device takes an account. |
| `stolen-device-links-nobody` (known gap) | Expected to fail. It is the first property without the exception for a stolen device. | See the finding below. |
| `newcomer-knows-of-a-removal` (known gap) | Expected to fail. It says that a new contact never believes a removed device. | See the finding below. |

Code: `crates/pigeon-core/src/directory/linked/` (`check_signatures`, `stands`,
`takes_word_of`, `merged`), `crates/pigeon-core/src/directory/account.rs`
(`AccountName::new`), and `crates/pigeon-core/src/client/transaction/persons/`
(`linking.rs`, `linked.rs` `stage_hear_links`).

#### Findings

1. **A stolen, unlocked device links devices until it is removed.** Each device signs with
   its own key and can link any other, so a thief can too. The user removes the stolen
   device, and what it linked goes with it.
2. **Whoever never heard of a removal believes the removed device.** That is a contact who
   has not got the note yet, and anyone the thief meets later.

The model takes from MLS that a chat proves who wrote. It has three devices for a person,
and a contact hears of one link, one removal, and one more link. It does not cover two
devices that remove each other, how statements merge in other orders, limits, lost
statements, malformed ones, a consent that is taken back, or what the user's own devices
tell each other about a contact (`stage_learn_links`).
`crates/pigeon-core/src/directory/linked/tests.rs` and
`crates/pigeon-core/tests/linked_schedule.rs`, `linked_devices.rs`, and `linked_hostile.rs`
test those.

### Groups of linked people (`linked_groups.pv`)

A commit in a version 6 group shows what a person's own device signed about their linked devices
([ADR 0024](../docs/adr/0024-a-group-holds-linked-people-and-an-old-one-is-replaced.md),
[design](../docs/design/linked-people-in-groups.md)). The attacker is the network, the relay, any
member, and an admin of every group. It may steal any device of an honest person, also one that
was removed.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `device-enters-a-linked-group-only-by-a-confirmed-link` | A device enters a group as someone's only if the user confirmed it on the device that linked it, or that device was stolen. | An admin adds a device of their own to someone else. |
| `device-enters-only-a-linked-group-it-agreed-to-join` | An honest device enters only a group that it agreed to join, as the person it named. | A device turns up in a group that its user never saw. |
| `lone-device-becomes-someones-only-by-its-own-consent` | A device that is in the group on its own becomes part of a person only if it agreed to that. | Someone takes over a member, and their role. |
| `device-leaves-only-on-its-persons-word` | A device leaves a person only if one of the person's devices said that it is removed, or once one of them was stolen. | An admin takes the user's phone out and leaves the tablet. |
| `lost-owner-leaves-only-on-its-persons-word`, `lost-owner-device-does-not-commit-its-own-removal` | The same when a plain member takes out an owner's only device. | A member takes the group from its owner. |
| `only-confirmed-devices-join-after-a-removal` | After a removal, a further device joins only if the user confirmed it on the device that is left, or chose to keep it. | A thief brings another device in with the removed one. |
| `removed-device-never-comes-back-to-a-group`, `removed-device-is-nobody-elses-either` | A removed device is not added again, as this person's or as another's. | The thief reads on under another name. |
| `group-follows-no-word-of-a-removed-device` | The group takes nothing more that the removed device says of the person. | The thief removes the user's devices in return. |
| `stolen-device-adds-nobody-to-a-group` (known gap) | Expected to fail. It is the first property without the exception for a stolen device. | See the finding below. |

Code: `crates/pigeon-core/src/directory/linked/spoken.rs`,
`crates/pigeon-core/src/group/policy/persons/linked.rs`,
`crates/pigeon-core/src/group/policy/context.rs`, and
`crates/pigeon-core/src/client/transaction/group_devices/speaking.rs`.

#### Finding

**A stolen, unlocked device links devices into its groups until it is removed**, as it does in
chats. Every member sees each change.

The model takes from MLS that every member follows the same commits in the same order, and that a
removed leaf has no key for what comes later. It has one person with three devices, and one link,
one removal, and one more link. It does not cover two devices that remove each other, how a role
passes on, limits, or an admin who delays a commit.
`crates/pigeon-core/src/group/policy/linked_tests.rs` and
`crates/pigeon-core/tests/linked_groups.rs` test the first three.

### Replacing an old group (`group_upgrade.pv`)

The owner's app offers the members of an old group a new one, each member's app answers, and the
new group takes everyone in
([design](../docs/design/linked-people-in-groups.md#upgrading-a-version-4-group)). The attacker is the
network, the relay, and any member, also an admin. It may steal the owner's devices.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `members-upgrade-only-when-the-owners-user-agreed` | A member goes only to a group that the owner's user agreed to on the device that offered it, or once a device of the owner's was stolen. | An admin takes everyone to a group of their own. |
| `members-join-the-group-that-the-upgrader-made` | The group that a member joins is the one that this device made. | Someone else makes a group with the id in the offer. |
| `no-offer-to-an-app-that-cannot-read-it` | An offer goes out only after the member's app said that it reads the new kind of group. | A released app shows a message it can't read, or is left behind. |
| `nobody-is-added-without-an-answer` | A member is added to the new group only after their app answered this device's offer. | A member turns up in a group that their app can't read. |
| `a-device-left-out-learns-nothing-of-the-new-group` | Whoever was not added learns no secret of the new group, also with every key of the owner's stolen devices. | A lost device reads on in the new group. |
| `nobody-follows-a-device-known-as-removed` | A member takes no offer of a device that they know was removed. | A thief takes the user's friends to a group of their own. |
| `stolen-device-takes-nobody-along` (known gap) | Expected to fail. It is the first property without the exception for a stolen device. | See the finding below. |

Code: `crates/pigeon-core/src/client/transaction/group_upgrade/` and
`crates/pigeon-core/src/directory/linked/bare.rs`.

#### Finding

**A stolen device of the owner's takes along the members who have not heard that it was removed.** Such a device could already change the old group. Members see the upgrade, and the
app names who is in only one of the two groups. The same goes for a member who answered the offer
before they heard: `nobody-follows-a-device-known-as-removed` speaks of what they knew when the
offer came.

The model takes from MLS that a message in the old group is its sender's, and that a Welcome opens
only with the KeyPackage it is for. It has two devices of the owner's and one other member. It does
not cover two offers at the same time, a cancelled upgrade, a client that is added while an offer is on
its way, who becomes an admin, or that the old group closes. Nor does it cover an admin of the old
group who adds a member to the new one after the first Welcome was lost. The member trusts that admin
to add them to the right group. `crates/pigeon-core/tests/group_upgrades.rs` and `group_upgrade_delays.rs` test these.

### Typing a code to link a device (`device_linking.pv`)

A person scans the QR code of a new device with one they have, types a code from that one
into the new one, and confirms ([design](../docs/design/linked-devices.md#linking-a-device)).
The attacker is the network and the relay. It has a photo of every QR code and sees every
typed code as soon as a screen shows it.

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `new-device-agrees-only-to-its-own-person` | A new device agrees only to a device of the person who holds it, whoever scanned its QR code first. | Someone with a photo of the screen takes the new device for their own person, and what the user writes on it goes to them. |
| `new-device-agrees-to-that-person-id` | The person id that it agrees to is the one of that person. | A device in the middle swaps the person. |
| `person-links-only-a-device-they-hold-and-that-agreed` | If a person scans only their own new devices, each device they link is one of those and agreed to it. | A stranger's device joins and reads new messages. |
| `person-links-no-stranger-whatever-they-scan` (known gap) | Expected to fail. It is the property above without the condition on what the person scans. | See the finding below. |

Code: `crates/pigeon-client/src/client/device_code.rs` (`commitment`, `code`) and
`crates/pigeon-client/src/client/linking/` (`offer.rs`; `mod.rs` `offer_link`, `scan_link`,
`confirm_link`; `codes.rs` `enter_link_code`; `handshake.rs` `hear_link_hello`, `hear_link_challenge`,
`hear_link_reveal`, `hear_link_consent`).

#### Findings

1. **A person can be talked into linking a stranger's device.** ProVerif finds the attack
   on `person-links-no-stranger-whatever-they-scan`: the person scans a code that the
   stranger made, passes on the typed code, and confirms. A host says what the prompt
   means, and every device and contact gets a notice.
2. **The typed code carries the proof, not the secret in the QR code.** The secret keeps
   away devices that never saw the screen.

The model takes from MLS that a chat is secret and authentic. It does not cover the time
limit, the limit of three wrong codes, a blind guess, cancelling, or restarts. The Rust
tests in `crates/pigeon-client/src/client/tests/linking.rs` cover all but the guess.

### Linking when the new device scans (`device_linking_other_way.pv`)

A device that cannot scan shows the QR code. The new device scans it and shows the typed
code, the person types that on the device they have, and the new device then agrees
([design](../docs/design/linked-devices.md#when-the-device-the-user-has-cannot-scan)). The
attacker is the same.

| Name | What it says | If it fails |
| --- | --- | --- |
| `person-links-only-their-own-device-that-scanned` | A device that shows a QR code and asks for the typed code links only a device of the same person, which agreed. | Someone with a photo of the screen joins and reads new messages. |
| `new-device-that-scans-its-own-person-agrees-to-that-id` | A new device that scans one of its own person's agrees to that person's id. | A device in the middle swaps the person. |
| `new-device-joins-no-stranger-whatever-it-scans` (known gap) | Expected to fail. A new device joins only its own person, whatever it scans. | See the finding below. |

Code: `crates/pigeon-client/src/client/device_code.rs` (`commitment`, `code`) and
`crates/pigeon-client/src/client/linking/` (`offer.rs`; `other_way.rs`
`offer_link_as_existing`, `scan_link_as_new`, `hear_link_request`, `say_link_hello`;
`codes.rs` `enter_link_code`; `mod.rs` `confirm_link`; `handshake.rs` `hear_link_hello`,
`hear_link_challenge`, `hear_link_reveal`, `hear_code_typed`, `hear_link_consent`).

#### Finding

**A new device that scans a stranger's QR code joins the stranger.** Nothing is typed on a
new device that scanned, and the stranger's device says whether the code was typed. So
`scan_link_as_new` refuses a device that has contacts, groups, or blocked people, and a host
offers it only where a new device is set up.

A device takes part in one link at a time, in one direction. The two models do not cover
runs that mix the directions.

## Each property can fail

`formal/mutants.tsv` lists a broken variant of each guarded check. The script
applies each one to a copy of the model and requires ProVerif to find an attack
on the properties that check guards. A property that cannot fail proves
nothing, so CI runs these on every change too.

| Variant | The code change it stands for | Properties ProVerif breaks |
| --- | --- | --- |
| `no-member-id-check` | `join` stops comparing the creator's member id with the scanned one | adder authentication, first-message secrecy, adder message authentication |
| `no-root-binding-check` | `MlsLeafBinding::from_leaf` stops verifying the root key's signature over the leaf key | adder authentication, first-message secrecy |
| `no-named-peer-check` | `PeerKeyPackage::parse` accepts a KeyPackage issued for someone else | owner authentication |
| `no-issue-time-floor` | `stage_receive_key_package` drops the `key_package_floor` check | owner authentication (replay) |
| `key-package-answers-many-welcomes` | a joined KeyPackage stays pending and the group-id duplicate check is gone | adder authentication (replay) |
| `adder-card-update-names-anyone` | the adder's `admit_payload` stops checking that a card update names the sender | card updates |
| `owner-card-update-names-anyone` | the card owner's `admit_payload` stops checking that a card update names the sender | card updates |
| `no-mailbox-challenge-domain` | the client signs the relay's nonce without `pigeon/mailbox-challenge/v1` | owner authentication, owner message authentication, reply secrecy |
| `no-address-check` | `verify_ownership` stops checking that the key hashes to the address | mailbox ownership |
| `challenge-not-taken` | `Auth` leaves `pending_challenge` in place, so an answer can be replayed | mailbox ownership |
| `no-welcome-hash-check` | `take_fetched_welcome` stops matching the hash in the notice | Welcome drops |
| `fetch-not-taken` | `take_fetched_welcome` leaves the pending fetch, and the duplicate group check is gone | Welcome drops |
| `replaced-reads-messages` | `can_read` also accepts a replaced capability | replaced capabilities |
| `rights-fixed-at-authentication` | the relay serves message requests to any authenticated session, including one answered `replaced` | replaced capabilities |
| `group-challenge-not-taken` | `answer` leaves the pending challenge in place, so an answer can be replayed | group capability authentication |
| `no-code-comparison` | the person taps "Codes match" without comparing the codes | every identity move property |
| `old-phone-skips-its-tap` | `advanceAfterConfirmation` on the old phone stops requiring `localConfirmed` | both secrecy properties, old phone authentication |
| `new-phone-skips-its-tap` | `receiveChunk`, `receiveArchiveEnd`, and `receiveRetired` stop requiring `localConfirmed` | new phone staging, activation, frame order |
| `no-sequence-check` | `IdentityMoveChannel.open` stops requiring the next sequence number | frame order |
| `no-chunk-locator-check` | `AttachmentOpener::open` stops comparing the blob's locator with the pointer's | attachment opening |
| `attachment-key-not-random` | `AttachmentSealer::new` skips `getrandom` and keeps the all-zero key | attachment secrecy |
| `no-blob-put-signature-check` | `authorize` stops calling `verify_blob_put` | group blob signer |
| `replaced-capability-stores-blobs` | `authorize` stops checking `can_append`, so a replaced capability stores blobs | current capability |
| `no-relay-locator-check` | `Blob::verify` stops checking that the bytes hash to the locator | relay locator |
| `media-ad-drops-id` | `MediaStore.associatedData` leaves out the attachment id | media store |
| `media-id-names-the-first-locator` | `MessageAttachment.id(of:)` names media by the first chunk locator again | app display |
| `media-ad-drops-index` | `MediaStore.associatedData` leaves out the segment index | media store |
| `no-member-id-binding` | `decode_content` stops checking that the content's root key hashes to the MLS sender's member id | group messages, group changes, group read receipts, group delivery receipt sender |
| `no-content-group-check` | `decode_content` stops checking that the content's group id is the ciphertext's group | group messages, group changes, group delivery receipt sender |
| `no-original-sender-check` | `check_message_change` stops comparing the changer with the original's sender | group changes, 1:1 changes |
| `group-change-any-conversation` | `applyEdit` and `applyDeletionForEveryone` look the target up in any group | group changes |
| `app-names-every-original-by-the-contact` | the app's `original` names this device's own 1:1 messages by the contact too | 1:1 changes |
| `app-change-any-chat` | `changeableDirectMessage` looks the target up in any 1:1 chat | 1:1 changes |
| `terminal-changes-own-messages` | `received_mut` stops skipping this user's own messages | 1:1 changes |
| `terminal-change-any-chat` | `received_mut` looks the target up in any 1:1 chat | 1:1 changes |
| `person-group-change-by-anyone` | `original` stops comparing the persons | group changes by persons |
| `person-group-change-any-group` | the target is looked up in any group | group changes by persons |
| `person-group-no-member-id-binding` | `decode_content` stops checking that the credential is the sender's | group changes by persons |
| `read-receipt-for-any-sender` | `change_event` reports read ids whose original sender is someone else | group read receipts |
| `direct-read-receipt-any-chat` | `recordRead` and `mark_read` look the id up in any 1:1 chat | 1:1 read receipts |
| `ack-from-anyone` | `apply_delivery_acknowledgement` stops checking the ledger's intended members | group delivery receipt count |
| `ack-any-destination` | the core clears a pending 1:1 item whatever its destination | 1:1 delivery receipts |
| `no-registration-signature-check` | `verify_registration` stops checking the signature on a registration that answers the admission challenge | registration signature |
| `stored-registration-skips-signature-check` | `verify_registration` stops checking the signature, and an unsigned copy of a stored registration is answered `registered`. It changes no state. | registration signature |
| `no-admission-solution-check` | `verify_admission_solution` is not called | admission |
| `no-receipt-signature-check` | `CoordinatorReceipt::verify` stops checking the coordinator's signature | coordinator order |
| `no-entry-hash-check` | `CoordinatorReceipt::verify` stops comparing the candidate's SHA-256 with `entry_hash` | coordinator order |
| `no-receipt-coordination-id-check` | `CoordinatorChain::accept` stops comparing the receipt's coordination id with the group's | coordinator order |
| `no-prior-receipt-check` | `CoordinatorChain::accept` stops comparing `prior_receipt_hash` with its receipt head | chain |
| `no-recovery-context-check` | `RecoveryCertificate::verify` skips `verify_context` | recovery |
| `endorser-signs-any-context` | `stage_apply_group_recovery_proposal` endorses without `RecoveryProposal::verify` | recovery |
| `duplicate-endorser-counts-twice` | `RecoveryCertificate::new` stops refusing a repeated signer | recovery |
| `ineligible-endorser-counts` | `RecoveryCertificate::verify` stops checking `eligible.contains` and `can_endorse_recovery` | recovery |
| `no-member-keys-check` | `validate_invariants` stops calling `GroupMemberKeys::verify` | recovery |
| `no-endorsement-signature-check` | `RecoveryEndorsement::verify` stops checking the recovery key's signature | recovery |
| `two-devices-of-one-admin-count-twice` | `RecoveryCertificate::verify` counts endorsers by device in a version 5 group | recovery of persons |
| `commit-lists-an-unpinned-signer` | `GroupPersons::check_trust` takes a list whatever key signed it | listed devices, the owner's devices, list removals |
| `no-list-signature-check-in-a-commit` | `DeviceEvidence::read` skips the signature | listed devices, the owner's devices, list removals |
| `added-leaf-not-on-the-list` | `GroupPersons::follow` skips the subset check on added leaves | listed devices, the owner's devices |
| `leaf-account-not-checked` | `require_claimed_accounts` is not called | groups a device agreed to join |
| `listed-device-removed` | `GroupPersons::follow` lets the committer choose who leaves | list removals |
| `commit-takes-an-older-list` | `GroupAccount::take` skips the version comparison | list order in a group |
| `newer-device-rejects-in-a-group` | `GroupPersons::reject` compares ages the wrong way round | which device rejects in a group |
| `no-rejection-signature-check` | `DeviceRejection::verify` skips the signature | rejections in a group |
| `invite-ticket-without-bearer-secret` | the ticket stops carrying a bearer secret, so its digest is public | link holders |
| `no-intent-signature-check` | `GroupInviteIntent::verify` stops checking the requester's root signature | requests in another member's name |
| `invite-request-id-not-consumed` | `open_request` stops refusing a consumed request id | requests in another member's name (replay) |
| `invite-reply-not-consumed` | the joiner keeps the join Pending after a reply, so a replayed reply applies again | the joiner's reply |
| `no-approved-progress-check` | the material branch accepts material for a request that is not `Approved` | approved requests |
| `no-material-requester-check` | the material branch stops comparing the material's member with the request's requester | the member who asked |
| `invite-material-not-taken` | the request stays `Approved` after its material adds a member | the member who asked (replay) |
| `no-invite-welcome-hash-check` | `take_fetched_welcome` stops matching the hash in the invite notice | the link's group |
| `invite-welcome-fetch-not-taken` | `take_fetched_welcome` leaves the pending fetch | the link's group (replay) |
| `invite-request-unsealed` | `seal_request` sends the intent without HPKE | request secrecy |
| `seal-key-from-the-group-id` | `seal_key` derives the key from the public group id instead of the MLS exporter | seal key secrecy |
| `seal-ad-drops-the-recipient` | `associated_data` leaves out the recipient's mailbox | sealed message recipient |
| `accepts-flag-ignored` | `stage_receive_message` sets `peer_accepts_sealed` for any payload | sealing only to a peer that accepts |
| `header-names-the-sender` | the session envelope keeps the sender's mailbox | unlinkability |
| `seal-key-names-the-chat` | `seal_key` derives the key from the group id | unlinkability |
| `message-left-unsealed` | `encrypted_item` sends the plain MLS message to a peer that accepts sealing | unlinkability |
| `list-taken-from-outside-the-chat` | `stage_offered_list` takes a list from the envelope and not from the MLS plaintext | the kept list |
| `newer-device-rejects-an-older-one` | `Person::reject` skips the age comparison | which device rejects |
| `rejection-from-outside-the-chat` | `stage_peer_rejection` takes a rejection that MLS did not authenticate | rejections |
| `no-list-check-after-a-key-is-dropped` | `ListedPerson::replace` takes an unverified list once the old key is gone | the list under the next key |
| `copy-from-any-sender` | `stage_receive_application` takes a copy from a device that is not the user's | copies |
| `account-read-outside-the-chat` | `stage_receive_header` reads the account from the envelope and not from the MLS plaintext | recorded accounts |
| `no-list-signature-check` | `PinnedDirectory::verify` accepts any signature on the first list | signed lists, listed devices, the owner's devices |
| `no-newer-list-signature-check` | `PinnedDirectory::verify` accepts any signature on a later list | signed lists |
| `no-list-version-check` | `ListedPerson::replace` takes an older list | list order |
| `device-joins-on-the-lists-word` | `Person::speaks_through` stops asking whether the device named the account | accounts a device named |
| `device-joins-on-its-own-word` | `Person::speaks_through` stops asking whether the list names the device | listed devices, the owner's devices |
| `no-recipient-account-check` | `stage_receive_header` takes a payload for another account | payloads for the device's account |
| `history-ad-drops-the-name` | `associated_data` leaves out the entry's name | entry names |
| `history-seal-key-from-the-key-id` | `EntryKeys::derive` makes the sealing key from the public key id | history secrecy, the new key, entry names, imported messages |
| `history-records-a-claimed-sender` | `observed` takes a message's sender from its content and not from MLS | imported messages |
| `no-imported-edit-sender-check` | `apply_new` stops calling `may_change` for an imported edit | imported edits |
| `history-key-not-replaced` | `rotate_key` leaves devices writing with the old key | the new key |
| `history-name-without-a-key` | `EntryKeys::name` hashes the fact id without a key | which message an entry is |
| `approval-nonce-not-committed-to` | `hear_reveal` stops comparing the nonce with the commitment | person approves only a device they hold, old messages stay secret |
| `approval-nonce-opened-twice` | `hear_challenge` answers a second challenge with the same nonce | person approves only a device they hold, old messages stay secret |
| `approval-code-names-no-device` | `commitment` and `code` leave out the two member ids | person approves only a device they hold, old messages stay secret |
| `approval-not-asked-for` | `next_upload` sends without an approval | old messages go only to the approved device, old messages stay secret |
| `approval-counts-for-any-device` | `approve_history` approves the account and not one device | old messages go only to the approved device, old messages stay secret |
| `bundle-from-any-chat` | `hear_bundle` takes a bundle from any sender | new device takes what its older device gave |
| `recovery-copy-tag-not-checked` | `Setup::read` and `notice` skip the MAC | restored key is one an own device sealed, only an own device closes a recovery key |
| `recovery-mac-key-from-the-public-id` | `RecoveryKey::setup` derives the MAC key from what the store sees | restored key is one an own device sealed, only an own device closes a recovery key |
| `recovery-seed-from-the-public-id` | `RecoveryKey::keypair` derives the seed from what the store sees | backup store learns no text, removed device reads nothing in a later backup, text after a restore stays secret, replaced recovery key opens nothing sealed later |
| `restored-device-writes-with-a-restored-key` | `restore_backup` makes no new key, or one older than a restored key | text after a restore stays secret |
| `replacement-seals-to-the-old-recovery-key` | `keep_recovery_copy` goes on with the old public half | replaced recovery key opens nothing sealed later |
| `replacement-keeps-the-history-key` | `confirm_recovery_key` asks for no new key | replaced recovery key opens nothing sealed later |
| `device-that-heard-keeps-the-history-key` | `settle_recovery` asks for no new key when it closes a recovery key | replaced recovery key opens nothing sealed later |
| `backup-history-key-not-rotated` | the others keep the history key when a device leaves | removed device reads nothing in a later backup |
| `no-link-signature-check` | `check_signatures` skips the linking device's signature | only a device the user confirmed joins |
| `no-link-consent-check` | `check_signatures` skips the new device's signature | device joins only a person it agreed to |
| `consent-names-no-person` | `consent_transcript` leaves out the person and the linking device | device joins only a person it agreed to |
| `removal-from-outside-the-chat` | `stage_hear_links` takes a statement that no chat authenticated | only the person's devices remove one |
| `removal-by-any-sender` | `takes_word_of` accepts any sender | only the person's devices remove one |
| `link-without-the-typed-code` | `enter_link_code` stops comparing the code | both properties of a new device that agrees |
| `link-nonce-not-committed-to` | `hear_link_reveal` stops checking the commitment | both properties of a new device that agrees |
| `link-code-names-no-device` | the commitment and the code leave out the devices and the person | both properties of a new device that agrees |
| `link-without-an-answer` | `confirm_link` works before the new device agreed | linking only a device that agreed |
| `link-other-way-without-the-typed-code` | `enter_link_code` stops comparing the code on the device that the person has | linking only a device of the person |
| `link-other-way-nonce-not-committed-to` | `hear_link_reveal` stops checking the commitment on a new device that scanned | linking only a device of the person |
| `links-of-a-removed-device-stand` | `stands` ignores the kept list | removed device links nobody |
| `link-undoes-a-removal` | `current` counts a removed device that has a link | removed device never comes back, removed device is not believed |
| `removed-device-still-speaks` | `takes_word_of` accepts a removed device | removed device is not believed |
| `no-reserved-directory-name` | `AccountName::new` lets a directory take the reserved name | linked person is no directory account |
| `no-link-check-in-a-group-commit` | `check_signatures` skips the linking device's signature in a commit | confirmed links in a group |
| `added-device-not-in-the-statement` | `followed_linked` skips the check that an added leaf is current | confirmed links in a group |
| `linked-leaf-for-another-group` | an added leaf's member keys name another group | groups a linked device agreed to join |
| `no-consent-check-in-a-group-commit` | `check_signatures` skips the new device's signature in a commit | a lone device's consent |
| `no-word-signature-check-in-a-group` | `SpokenDevices::verify` skips the signature on the statement | removals and lost owners in a group |
| `anyone-speaks-for-a-person-in-a-group` | `verify` and `takes_word_of` accept any speaker | removals and lost owners in a group |
| `word-does-not-name-its-speaker-or-devices` | `spoken_transcript` leaves out the statement's digest | removals and lost owners in a group |
| `lost-owner-commits-its-own-removal` | `drop_lost_admins` lets a device that it removes commit | who takes out a lost owner |
| `removed-devices-links-stand-in-a-group` | `merged` keeps what a removed device linked, though the user did not | what joins after a removal |
| `group-lets-a-link-undo-a-removal` | `merged` drops a removal when a link names the device again | a removed device in a group |
| `group-forgets-whose-a-removed-device-was` | `learn` keeps no former devices | a removed device as someone else's |
| `removed-device-still-speaks-in-a-group` | `takes_word_of` accepts a removed device | the word of a removed device |


## Findings

1. **The mailbox challenge does not name the relay.** This gap is known and
   documented in [SECURITY_MODEL.md §6.1](../docs/SECURITY_MODEL.md). ProVerif
   finds this attack on `challenge-answer-names-the-relay`:
   1. Mallory runs relay M and opens a subscription to Alice's address on
      honest relay R. R sends Mallory a nonce.
   2. Alice connects to M, and M sends her R's nonce as its own challenge.
   3. Alice signs `pigeon/mailbox-challenge/v1 || nonce` and returns it to M.
   4. Mallory forwards the answer to R, and R grants Mallory Alice's mailbox
      on R.

   Mallory can then read and acknowledge Alice's ciphertext on R. The content
   stays end-to-end encrypted, and acknowledging it deletes it from R.
2. **The Swift clients signed a nonce of any length.** This is fixed.
   Versions of the app before 2.6.0 ran their own mailbox code. Early ones passed
   the relay's decoded bytes to the transcript without checking that
   they were 32 bytes. The Rust core and the terminal client take a `[u8; 32]`.
   So in the app, only the domain string separated a mailbox answer from every
   other root-key signature. The `no-mailbox-challenge-domain` variant shows
   what the domain string guards. A malicious relay sends
   `binding_message(Alice's root, Mallory's leaf key)` as the nonce, and Alice
   signs it. Mallory uses that signature to issue KeyPackages as Alice, and Bob
   then opens a chat with "Alice" that Mallory controls. The domain string kept
   this attack from working. The app and its notification extension now answer through
   `pigeon-client`, which takes a `[u8; 32]`. So two checks defend the
   answer, the domain string and the nonce length. The model is unchanged. It
   still shows what the domain string guards by itself.
3. **Some checks are redundant in the model.** Removing any one of these checks
   leaves every property proved:
   - The adder's named-peer check in `join`.
   - The credential checks in `MlsLeafBinding::from_leaf`.
   - The KeyPackage reference match in `stage_receive_welcome`.

   The adder's named-peer check and OpenMLS's own-leaf check are each enough.
   Removing both breaks adder authentication. These checks are defense in
   depth, not weaknesses.
4. **Later models list their findings in their own sections.** These are the
   ones that matter most:
   - The app named stored media by an attachment's first chunk locator, so a
     dishonest group member could make the app show their bytes as another
     member's attachment. This is fixed, and
     `app-shows-only-the-senders-attachment` in
     [Attachments](#attachments-attachmentspv) now holds.
   - A plain member can block a group recovery by registering the replacement
     coordination id first. This is the `coordination-id-registered-by-its-admin`
     gap in
     [Group registration](#group-registration-admission-coordinator-receipts-and-recovery-group_coordinationpv).
   - The 12-digit identity move code lets an attacker in the middle search
     for a match, because neither phone commits to its input first. The
     symbolic model can't show this. See
     [Identity move](#identity-move-identity_movepv).

## Assumptions

- **Symbolic cryptography.** ML-DSA-65 is an unforgeable signature (EUF-CMA)
  whose signatures reveal their message. ML-KEM-768 is an IND-CCA KEM, so only
  the decapsulation key opens a ciphertext. AES-256-GCM, SHA-256, SHA-384, and
  the MLS key schedule are ideal one-way functions. Each domain-separated
  message is its own constructor. That needs the domain strings to be
  prefix-free, which the script checks.
- **MLS is abstracted.** A KeyPackage is signed by its leaf key. A Welcome
  encapsulates the group secret to the KeyPackage's init key, and it carries a
  GroupInfo signed by the creator's leaf. The model leaves out the ratchet
  tree, the key schedule, the secret tree, and the replay protection based on
  generations.
- **The issue-time rule is a restriction.** `restriction` in `first_contact.pv`
  says that a card owner accepts each pair of peer and issue time at most once.
  The code is stricter, because it also refuses older times. Every trace that
  the code allows is in the model, so a proof still covers the code.
- **The notice channel is given.** `welcome_drop.pv` sends the locator notice
  under a key that only the admin and the member share. The key stands for
  their 1:1 chat, which `first_contact.pv` proves. A member who joins by invite
  gets the notice sealed to its reply inbox and signed by the invite mailbox
  key, which `invite_link.pv` covers.
- **The Welcome-drop attacker is generous.** The model lets the relay build a
  Welcome to the member's KeyPackage for a group of the relay's own. The real
  `GroupEngine::join_welcome` also checks the group policy, which the model
  leaves out. The proof holds against this stronger attacker. The models do
  not check whether the policy check by itself would stop a substituted
  Welcome.

## What is not covered

- MLS itself. These are some of its published analyses:
  - Bhargavan, Beurdouche, and Naldurg, "Formal Models and Verified Protocols
    for Group Messaging" (Inria, 2019).
  - Alwen, Coretti, Dodis, and Tselekounis, "Security Analysis and
    Improvements for the IETF MLS Standard for Group Messaging" (CRYPTO 2020).
  - Brzuska, Cornelissen, and Kohbrok, "Security Analysis of the MLS Key
    Derivation" (IEEE S&P 2022).
  - Wallez, Protzenko, Beurdouche, and Bhargavan, "TreeSync: Authenticated
    Group Management for Messaging Layer Security" (USENIX Security 2023).
- The primitives and their implementations, which are OpenMLS, RustCrypto
  `ml-dsa`, CryptoKit, and the code in this repository. A person compares the
  models with the code by hand.
- Compromise. No key ever leaks in the models, so they do not check forward
  secrecy or post-compromise security.
- Privacy and metadata beyond sealed sender, such as what a relay learns from
  a KeyPackage.
- The crossing-KeyPackage rule (which side creates the chat), the 50-request
  cap and which request it evicts, the card inside a message request, blocking,
  contact removal, and the
  1,024-entry list of removed peers. The model keeps every issue-time floor
  forever. So it says nothing about a KeyPackage replayed after its peer has
  left that list.
- A change that is still in flight. The coordination model has no pending
  commits, so it doesn't check that a member drops its own when another commit
  or a recovery becomes canonical. `group_unfinished_changes.rs` tests it.
- When a former member may be added again (`readmits`). The Welcome drop model
  checks only that a member joins a Welcome a notice names.
- What a card update changes. The model checks only which member id the update
  may name. It does not check the relay URLs that the update installs or its
  `issued_at_ms` ordering.
- Some parts of group capabilities. These are the time and generation bounds
  on a replaced capability, more than one replacement, dissolution, and the
  push scope. The group challenge transcript does not
  name the relay either. The model has one honest relay, so it does not check
  whether another relay could forward a member's answer, as
  `challenge-answer-names-the-relay` shows for mailboxes.
- The group policy and push.
- Parts of Pigeon that run no protocol between parties, so there is nothing
  for ProVerif to check:
  - The framing of relay items (`pigeon-mesh`), which carries MLS ciphertext
    and does no cryptography.
  - The app's encrypted local store and the `pigeon-client` vault, which seal data
    under a local key with AES-256-GCM or XChaCha20-Poly1305.
  - Trust levels and safety numbers, which
    [Message changes](#message-changes-and-receipts-message_changespv)
    explains.
  - Link previews, which only the sender fetches and which then travel
    inside an MLS message.
  - Relay TLS, which no message's secrecy depends on.
- Each section's own "Not covered" list.
