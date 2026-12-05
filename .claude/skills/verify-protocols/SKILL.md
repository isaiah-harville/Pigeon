---
name: verify-protocols
description: Check a change to Pigeon's first-contact (KeyPackage, Welcome, and card update), relay mailbox ownership, group Welcome drop, or group relay capability code against the ProVerif models in formal/. Use when a diff touches any file in this skill's coverage record, changes a domain string, or changes formal/ itself, and before saying such a change is done.
---

# Verify protocols

`formal/` holds ProVerif models of four Pigeon protocol steps. Each model
names the code it describes. A model only proves something about the code while
it still describes that code, so a change to covered code needs a look at the
model, not just a rerun. `formal/README.md` states each property and its
harm in plain words.

Sync commit: `31f52c6`. At this commit the models were last confirmed to
describe the covered code below.

## 1. Does the change touch verified code?

Run:

```sh
git diff --stat 31f52c6..HEAD -- \
  pigeon-core/src/pairwise/mod.rs \
  pigeon-core/src/client/transaction/pairwise/ \
  pigeon-core/src/identity/mls_leaf.rs \
  pigeon-core/src/identity/mls.rs \
  pigeon-core/src/identity/contact.rs \
  pigeon-core/src/identity/signing.rs \
  pigeon-core/src/client/transaction/group_welcome.rs \
  pigeon-core/src/client/transaction/group_creation.rs \
  pigeon-core/src/group/relay.rs \
  pigeon-relay/src/mailbox/connection.rs \
  pigeon-relay/src/mailbox/mod.rs \
  pigeon-relay/src/group/connection/ \
  pigeon-relay/src/group/protocol.rs \
  pigeon-relay/src/group/store/ \
  pigeon-client/src/relay/mod.rs \
  pigeon-client/src/client/mod.rs \
  Pigeon/Shared/MailboxProtocol.swift \
  Pigeon/Pigeon/Core/Transport/RelayTransport.swift \
  Pigeon/PigeonNotificationService/MailboxDrainer.swift \
  formal/ scripts/verify-protocols.sh
```

Add your uncommitted diff (`git diff -- <same paths>`). Also look for covered
functions that moved or were renamed, and for new code that reaches the same
state: a new caller of `pairwise::create` or `pairwise::join`, a new place that
sets `pending_key_package_ref` or `key_package_floor`, a new direct
application that changes a contact, a new relay path that grants a mailbox, a
new caller of `GroupEngine::join_welcome`, or a new group relay request that
skips the current-set check (`can_read`, `can_append`, the controller lookup). If nothing
covered changed, run the check once (step 2) and stop.

## Coverage record

| Property (`formal/properties.tsv`) | Model | Code it describes |
| --- | --- | --- |
| `adder-joins-only-the-card-owners-chat`, `first-message-stays-secret`, `adder-accepts-only-the-owners-messages` | `first_contact.pv` `Adder` | `pairwise/mod.rs`: `issue_key_package`, `outstanding_key_package`, `PairwiseWelcome::is_for`, `join`, `encrypt`, `decrypt`; `pairwise/inbound.rs`: `stage_receive_welcome`; `pairwise/outbound.rs`: `stage_key_package`, `stage_key_package_again`, `flush_queued`; `mls_leaf.rs`: `MemberId::of`, `MlsLeafBinding::pairwise`, `MlsLeafBinding::from_leaf`; `mls.rs`: `MlsIdentityBinding::create`, `verify`, `binding_message` |
| `owner-chat-answers-an-issued-key-package`, `owner-reply-stays-secret`, `owner-accepts-only-the-adders-messages` | `first_contact.pv` `CardOwner` and the `restriction` | `pairwise/mod.rs`: `PeerKeyPackage::parse`, `create`, `decrypt`; `pairwise/inbound.rs`: `stage_receive_key_package` (the `key_package_floor` check), `admit_requester`; `pairwise/contacts.rs`: `take_retired_floor` |
| `card-update-names-its-sender` | `first_contact.pv` `Adder` and `CardOwner` receive loops | `pairwise/inbound.rs`: `admit_payload` (the `ContactCardUpdate` member id check); `pairwise/outbound.rs`: the matching send-side check |
| the same owner properties, through `MailboxOwner` | `first_contact.pv` `MailboxOwner` | `contact.rs`: `mailbox_challenge_transcript`; `signing.rs`: `sign_mailbox_challenge`; `MailboxProtocol.swift`: `challengeTranscript`, `answer`; `RelayTransport.swift`: `authenticate`; `MailboxDrainer.swift`; `pigeon-client/src/relay/mod.rs`: `serve_mailbox`; `pigeon-client/src/client/mod.rs`: `sign_relay_challenge` |
| `relay-grants-a-mailbox-only-to-its-key-holder`, `challenge-answer-names-the-relay` | `mailbox_ownership.pv` | `pigeon-relay/src/mailbox/connection.rs`: `Subscribe`, `InviteSubscribe`, and `Auth` handling, `pending_challenge`; `pigeon-relay/src/mailbox/mod.rs`: `mailbox_address`, `challenge_transcript`, `verify_ownership` |
| `member-joins-only-a-noticed-welcome` | `welcome_drop.pv` | `group_welcome.rs`: `welcome_hash`, `keep_group_welcome`, `stage_send_group_welcomes`, `stage_fetch_welcome`, `take_fetched_welcome`; `group_creation.rs`: `stage_apply_group_welcome` (`pigeon-client` `settle_welcome_fetch` and the app only carry the fetched bytes to it) |
| `relay-grants-a-capability-only-to-its-key-holder`, `replaced-capability-reads-only-the-coordinator-log` | `group_capability.pv` | `pigeon-relay/src/group/connection/authentication.rs`: `challenge`, `answer`; `group/protocol.rs`: `challenge_transcript`, `verify_challenge`; `group/store/delivery.rs`: `resolve_capability`, `activate`, `can_read`, `can_append`, `replace_capabilities`; `group/store/replaced.rs`: `retire`, `is_replaced`, `can_read_coordinator`; the request gates in `group/connection/session.rs` and `welcome_drop.rs` `deposit`; `pigeon-core/src/group/relay.rs`: `challenge_transcript` |

## 2. Run the check

```sh
scripts/verify-protocols.sh
```

It builds ProVerif 2.05 on first use (needs OCaml: `brew install ocaml` or
`sudo apt-get install ocaml`), runs every model, and then runs every broken
variant in `formal/mutants.tsv`. It exits non-zero on any `FAIL` line. Logs
with full attack traces are in `target/verify-protocols/`, and each broken
variant's model is in `target/verify-protocols/mutants/`.

Each `FAIL` line says what went wrong:

- `expected property, ProVerif says false`: ProVerif found an attack. Go to
  step 3.
- `expected property, ProVerif says unproved`: ProVerif found a derivation but
  no concrete trace. It can be a real attack or an imprecise model. Treat it as
  a failure until you know which.
- `expected gap, ProVerif says true`: the known mailbox relay gap is closed.
  If the code now names the relay in the challenge transcript, change the row
  in `formal/properties.tsv` to `property` and update `formal/README.md` and
  `docs/SECURITY_MODEL.md` §6.1.
- `mutant ... it says true` or `its text occurs 0 times`: the model changed and
  a broken variant no longer breaks it, or no longer applies. Fix the row in
  `formal/mutants.tsv` so it again removes the check it names. Never delete a
  row to make the run pass.
- `domain strings`: a new domain string is a prefix of another. Rename one.

## 3. Is it a bug or a modeling error?

Read the trace in the log: the lines after `A trace has been found.` for the
failing query. Retell it as steps in the code's words: which function receives
which message, and which check it passes. Then replay each step against the
code at HEAD.

- If a step cannot happen in the code, the model is wrong. Fix the model to
  match the code, and say what was wrong.
- If every step can happen, the code breaks the property. That is a bug. Report
  the steps and the harm in one sentence each. Do not weaken the property or
  the model to make it pass.

## 4. Update the model when the change is intended

Write the model change from the code, before you rerun:

1. Change the model so each step again matches the code it names. A check the
   code makes is one `if` or pattern in the model. Keep comments that name the
   Rust or Swift function.
2. If the code adds a check, add a row to `formal/mutants.tsv` that removes it
   and names the properties it guards. Run the script and confirm the variant
   breaks them.
3. If the promise itself changed on purpose (an ADR, the doc comment, or
   `docs/SECURITY_MODEL.md` says so), change the query and its row in
   `formal/properties.tsv`, and update `formal/README.md`. Write down the old
   and new wording in the PR.
4. Update the coverage record above if functions moved.
5. Only when `scripts/verify-protocols.sh` passes and you have checked that the
   models describe the code at HEAD, move the sync commit above to HEAD.

For drift that built up over many commits without this skill, use
`/maintain-formal-verification-skill`.
