# Formal models of Pigeon's own protocol layers

MLS itself has published security analyses. The protocol steps that Pigeon
adds to MLS have none. This directory holds
[ProVerif](https://bblanche.gitlabpages.inria.fr/proverif/) models of four of
those steps:

- Opening a 1:1 chat from a QR card.
- Proving ownership of a relay mailbox.
- Fetching a group Welcome from a relay.
- A group relay's capability check across a capability replacement.

ProVerif checks each security property against an attacker who controls the
network, for any number of users and sessions. In the first three models, the
attacker also runs every relay. The group capability model checks an honest
relay against a removed member.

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

Code: `pigeon-core/src/pairwise/mod.rs` (`issue_key_package`,
`PeerKeyPackage::parse`, `create`, `PairwiseWelcome::is_for`, `join`,
`encrypt`, `decrypt`), `pigeon-core/src/client/transaction/pairwise/inbound.rs`
(`stage_receive_key_package`, `stage_receive_welcome`, `admit_payload`),
`pigeon-core/src/client/transaction/pairwise/outbound.rs` (`stage_key_package`,
`stage_key_package_again`),
`pigeon-core/src/identity/mls_leaf.rs` (`MemberId::of`,
`MlsLeafBinding::pairwise`, `MlsLeafBinding::from_leaf`), and
`pigeon-core/src/identity/mls.rs` (`MlsIdentityBinding`, `binding_message`).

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

Code: `pigeon-relay/src/mailbox/connection.rs` (`Subscribe` and `Auth`
handling, `pending_challenge`), `pigeon-relay/src/mailbox/mod.rs`
(`verify_ownership`, `mailbox_address`, `challenge_transcript`), and the client
transcript in `pigeon-core/src/identity/contact.rs`
(`mailbox_challenge_transcript`, which `pigeon-client` signs through
`sign_relay_challenge`) and `Pigeon/Shared/MailboxProtocol.swift`
(`challengeTranscript` and `answer`).

### Welcome drops (`welcome_drop.pv`)

| Property | Statement | Harm it prevents |
| --- | --- | --- |
| `member-joins-only-a-noticed-welcome` | A member joins only the group an admin added it to, with the secrets that admin's Welcome carried, and applies each Welcome once. | A relay swaps the stored Welcome and puts the member in a group of the relay's choosing. |

Code: `pigeon-core/src/client/transaction/group_welcome.rs`
(`keep_group_welcome`, `stage_send_group_welcomes`, `stage_fetch_welcome`,
`take_fetched_welcome`, `welcome_hash`) and
`pigeon-core/src/client/transaction/group_creation.rs`
(`stage_apply_group_welcome`).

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

Code: `pigeon-relay/src/group/connection/authentication.rs` (`challenge`,
`answer`), `pigeon-relay/src/group/protocol.rs` (`challenge_transcript`,
`verify_challenge`), `pigeon-relay/src/group/store/delivery.rs`
(`resolve_capability`, `activate`, `can_read`, `can_append`,
`replace_capabilities`), `pigeon-relay/src/group/store/replaced.rs` (`retire`,
`is_replaced`, `can_read_coordinator`), the request gates in
`pigeon-relay/src/group/connection/session.rs` and `welcome_drop.rs`
(`deposit`), and the client transcript in `pigeon-core/src/group/relay.rs`
(`challenge_transcript`).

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
   `Pigeon/Pigeon/Core/Transport/RelayTransport.swift` and
   `Pigeon/PigeonNotificationService/MailboxDrainer.swift` passed the relay's
   decoded bytes to `MailboxProtocol.challengeTranscript` without checking that
   they were 32 bytes. The Rust core and the terminal client take a `[u8; 32]`.
   So in the app, only the domain string separated a mailbox answer from every
   other root-key signature. The `no-mailbox-challenge-domain` variant shows
   what the domain string guards. A malicious relay sends
   `binding_message(Alice's root, Mallory's leaf key)` as the nonce, and Alice
   signs it. Mallory uses that signature to issue KeyPackages as Alice, and Bob
   then opens a chat with "Alice" that Mallory controls. The domain string kept
   this attack from working. `challengeTranscript` now takes a
   `MailboxChallengeNonce`, which holds only 32 bytes. Every app path answers
   through `MailboxProtocol.answer`, which closes the connection without
   signing when the nonce has any other length. So two checks defend the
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
  gets the notice sealed to their reply inbox (HPKE) and signed by the invite
  mailbox key. The model does not cover that path separately.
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
- Privacy and metadata, such as what a relay learns from a KeyPackage.
- The crossing-KeyPackage rule (which side creates the chat), the 50-request
  cap, the card inside a message request, blocking, contact removal, and the
  1,024-entry list of removed peers. The model keeps every issue-time floor
  forever. So it says nothing about a KeyPackage replayed after its peer has
  left that list.
- What a card update changes. The model checks only which member id the update
  may name. It does not check the relay URLs that the update installs or its
  `issued_at_ms` ordering.
- Some parts of group capabilities. These are the time and generation bounds
  on a replaced capability, more than one replacement, registration,
  dissolution, and the push scope. The group challenge transcript does not
  name the relay either. The model has one honest relay, so it does not check
  whether another relay could forward a member's answer, as
  `challenge-answer-names-the-relay` shows for mailboxes.
- Invite mailboxes (HPKE requests and replies), the identity move, the group
  policy, the coordinator's ordering, recovery, and push.
