---
name: verify-protocols
description: Check a change to Pigeon's first-contact (KeyPackage, Welcome, and card update), relay mailbox ownership, group Welcome drop, group invite link, group relay capability, registration, coordinator receipt, or recovery, identity move, attachment, message change and receipt, sealed sender, device list, group device, sealed history, device approval, recovery key, or linked device code against the ProVerif models in formal/. Use when a diff touches any file in this skill's coverage record, changes a domain string, or changes formal/ itself, and before saying such a change is done.
---

# Verify protocols

`formal/` holds ProVerif models of the protocol steps Pigeon adds on top of
MLS, one model per file. Each model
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
  crates/pigeon-core/src/pairwise/ \
  crates/pigeon-mesh/src/envelope.rs \
  crates/pigeon-core/src/client/transaction/pairwise/ \
  crates/pigeon-core/src/identity/mls_leaf.rs \
  crates/pigeon-core/src/identity/mls.rs \
  crates/pigeon-core/src/identity/contact.rs \
  crates/pigeon-core/src/identity/signing.rs \
  crates/pigeon-core/src/client/transaction/group_welcome.rs \
  crates/pigeon-core/src/client/transaction/group_creation.rs \
  crates/pigeon-core/src/client/transaction/group_join.rs \
  crates/pigeon-core/src/group/relay.rs \
  crates/pigeon-relay/src/mailbox/connection.rs \
  crates/pigeon-relay/src/mailbox/mod.rs \
  crates/pigeon-relay/src/group/connection/ \
  crates/pigeon-relay/src/group/protocol.rs \
  crates/pigeon-relay/src/group/store/ \
  crates/pigeon-client/src/relay/mailbox.rs \
  crates/pigeon-client/src/relay/drain.rs \
  crates/pigeon-client/src/client/mod.rs \
  apps/ios/Pigeon/Core/Identity/IdentityMoveChannel.swift \
  apps/ios/Pigeon/Core/Identity/IdentityMoveCoordinator.swift \
  apps/ios/Pigeon/Core/Identity/IdentityMoveStage.swift \
  apps/ios/Pigeon/Core/Identity/IdentityMoveSourceJournal.swift \
  apps/ios/Pigeon/Core/Identity/IdentityMoveArchive.swift \
  apps/ios/Pigeon/Features/Home/IdentityMoveView.swift \
  crates/pigeon-core/src/attachment/ \
  crates/pigeon-core/src/client/transaction/relay_signing.rs \
  crates/pigeon-client/src/attachment/transfer.rs \
  crates/pigeon-relay/src/blob/ \
  apps/ios/Pigeon/Core/Media/MessageAttachment.swift \
  apps/ios/Pigeon/Core/Session/SessionManager+Attachments.swift \
  apps/ios/Pigeon/Core/Storage/MediaStore.swift \
  crates/pigeon-core/src/message_change.rs \
  crates/pigeon-core/src/group/engine/creation.rs \
  crates/pigeon-core/src/group/message/content.rs \
  crates/pigeon-core/src/client/transaction/group_messaging/ \
  crates/pigeon-core/src/client/transaction/checkpoint.rs \
  crates/pigeon-core/src/client/transaction/snapshot.rs \
  crates/pigeon-client/src/change.rs \
  crates/pigeon-client/src/client/changes.rs \
  crates/pigeon-cli/src/history_changes.rs \
  apps/ios/Pigeon/Core/Session/MessageChanges.swift \
  apps/ios/Pigeon/Core/History/ChatMessage+History.swift \
  apps/ios/Pigeon/Core/History/SessionManager+History.swift \
  apps/ios/Pigeon/Core/Session/SessionManager+MessageChanges.swift \
  apps/ios/Pigeon/Core/Session/SessionManager+DirectHistory.swift \
  apps/ios/Pigeon/Core/Session/SessionManager+IdentityMove.swift \
  apps/ios/Pigeon/Core/Session/SessionManager+GroupHistory.swift \
  apps/ios/Pigeon/Core/Session/GroupConversation+Changes.swift \
  apps/ios/Pigeon/Core/Session/GroupEventReducer.swift \
  crates/pigeon-core/src/group/coordinator.rs \
  crates/pigeon-core/src/group/recovery.rs \
  crates/pigeon-core/src/group/policy/state.rs \
  crates/pigeon-core/src/group/policy/transitions.rs \
  crates/pigeon-core/src/identity/group/material.rs \
  crates/pigeon-core/src/client/transaction/group_policy/coordinator.rs \
  crates/pigeon-core/src/client/transaction/group_recovery.rs \
  crates/pigeon-relay/src/coordinator/store.rs \
  crates/pigeon-client/src/group_relay/admission.rs \
  crates/pigeon-client/src/group_relay/coordinator.rs \
  crates/pigeon-core/src/identity/group/invite.rs \
  crates/pigeon-core/src/identity/group/invite/ \
  crates/pigeon-core/src/identity/backup.rs \
  crates/pigeon-core/src/identity/group/hpke.rs \
  crates/pigeon-core/src/identity/group/reply.rs \
  crates/pigeon-core/src/identity/group/request.rs \
  crates/pigeon-core/src/identity/group/welcome.rs \
  crates/pigeon-core/src/client/transaction/group_invite/ \
  crates/pigeon-core/src/directory/ \
  crates/pigeon-core/src/group/evidence.rs \
  crates/pigeon-core/src/group/policy/persons.rs \
  crates/pigeon-core/src/group/policy/persons/ \
  crates/pigeon-core/src/group/policy/person_transitions.rs \
  crates/pigeon-core/src/group/policy/without_admins.rs \
  crates/pigeon-core/src/group/policy/context.rs \
  crates/pigeon-core/src/client/transaction/group_devices/ \
  crates/pigeon-core/src/client/transaction/group_policy/held.rs \
  crates/pigeon-core/src/client/transaction/group_readmission.rs \
  crates/pigeon-core/src/client/transaction/persons/ \
  crates/pigeon-client/src/history/ \
  crates/pigeon-client/src/client/history.rs \
  crates/pigeon-client/src/client/approval/ \
  crates/pigeon-client/src/client/device_code.rs \
  crates/pigeon-client/src/client/linking/ \
  crates/pigeon-client/src/client/history/ \
  crates/pigeon-client/src/client/observed.rs \
  crates/pigeon-client/src/client/person_events.rs \
  formal/ scripts/verify-protocols.sh
```

Add your uncommitted diff (`git diff -- <same paths>`). Also look for covered
functions that moved or were renamed, and for new code that reaches the same
state: a new caller of `pairwise::create` or `pairwise::join`, a new place that
sets `pending_key_package_ref` or `key_package_floor`, a new direct
application that changes a contact, a new relay path that grants a mailbox, a
new caller of `GroupEngine::join_welcome`, or a new group relay request that
skips the current-set check (`can_read`, `can_append`, the controller lookup).
Also look for a path that sends a move archive, takes move chunks, or
activates a staged move (`prepareIdentityMoveArchive`,
`IdentityMoveStage.stage`, `activate`); a new caller of `AttachmentOpener::new`
or `AttachmentPointer::from_proto`, a new place that stores media under an id,
a new blob put path, or a new signer of `blob_put_transcript`; a new host path
that applies an edit, delete, or receipt, a lookup of a change's target
outside the sender's chat, or a caller of `check_message_change` that passes
something other than the authenticated sender; and a new caller of
`CoordinatorChain::accept`, a new place that endorses or verifies a
`RecoveryProposal`, or a relay path that inserts a group (`register_at`) or
skips the admission challenge; and a new way to get a `HeldList` other than
`PinnedDirectory::verify`, a new writer of `claimed_account` or `own_account`,
a new writer of `joined`, or code that acts for a person without `speaks_through`; a new way to change a version 5 roster that does not go through
`GroupPersons::add`, `follow`, `reject`, or `remove`; and a new caller of
`EntryKeys::encrypt` or `Merge::apply`, a new way to import history, or a check of
who changed a message that does not ask `may_change`; and a new caller of
`hand_over` or `start_sending`, or a new way for an `Answer` to become
`Approved`; and a new caller of `seal_to_backup`, or a new place that takes a history key
from a recovery copy; and a new way to get a `LinkedDevices` other than `verify`, `first`,
`with_link`, `without`, and `merged`. If nothing
covered changed, run the check once (step 2) and stop.

## Coverage record

| Property (`formal/properties.tsv`) | Model | Code it describes |
| --- | --- | --- |
| `adder-joins-only-the-card-owners-chat`, `first-message-stays-secret`, `adder-accepts-only-the-owners-messages` | `first_contact.pv` `Adder` | `pairwise/mod.rs`: `issue_key_package`, `outstanding_key_package`, `PairwiseWelcome::is_for`, `join`, `encrypt`, `decrypt`; `pairwise/inbound.rs`: `stage_receive_welcome`; `pairwise/outbound.rs`: `stage_key_package`, `stage_key_package_again`, `flush_queued`; `pairwise/contacts.rs`: `stage_ask_for_chat`; `client/transaction/persons/lists.rs`: `stage_ask_again`; `mls_leaf.rs`: `MemberId::of`, `MlsLeafBinding::pairwise`, `MlsLeafBinding::from_leaf`; `mls.rs`: `MlsIdentityBinding::create`, `verify`, `binding_message` |
| `owner-chat-answers-an-issued-key-package`, `owner-reply-stays-secret`, `owner-accepts-only-the-adders-messages` | `first_contact.pv` `CardOwner` and the `restriction` | `pairwise/mod.rs`: `PeerKeyPackage::parse`, `create`, `decrypt`; `pairwise/inbound.rs`: `stage_receive_key_package` (the `key_package_floor` check); `pairwise/requests.rs`: `admit_requester`; `pairwise/contacts.rs`: `take_retired_floor`, `retire_evicted_peer` |
| `card-update-names-its-sender` | `first_contact.pv` `Adder` and `CardOwner` receive loops | `pairwise/inbound.rs`: `admit_payload` (the `ContactCardUpdate` member id check); `pairwise/outbound.rs`: the matching send-side check |
| the same owner properties, through `MailboxOwner` | `first_contact.pv` `MailboxOwner` | `contact.rs`: `mailbox_challenge_transcript`; `signing.rs`: `sign_mailbox_challenge`; `crates/pigeon-client/src/relay/mailbox.rs`: `serve_mailbox`; `crates/pigeon-client/src/relay/drain.rs`: `Relay::drain`; `crates/pigeon-client/src/client/mod.rs`: `sign_relay_challenge` |
| `relay-grants-a-mailbox-only-to-its-key-holder`, `challenge-answer-names-the-relay` | `mailbox_ownership.pv` | `crates/pigeon-relay/src/mailbox/connection.rs`: `Subscribe`, `InviteSubscribe`, and `Auth` handling, `pending_challenge`; `crates/pigeon-relay/src/mailbox/mod.rs`: `mailbox_address`, `challenge_transcript`, `verify_ownership` |
| `member-joins-only-a-noticed-welcome` | `welcome_drop.pv` | `group_welcome.rs`: `welcome_hash`, `keep_group_welcome`, `stage_send_group_welcomes`, `stage_fetch_welcome`, `take_fetched_welcome`; `group_join.rs`: `stage_apply_group_welcome`; `group_readmission.rs`: `readmits`; `group_devices/requests.rs`: `stage_pass_on_welcome` (`pigeon-client` `settle_welcome_fetch` and the app only carry the fetched bytes to it) |
| `relay-grants-a-capability-only-to-its-key-holder`, `replaced-capability-reads-only-the-coordinator-log` | `group_capability.pv` | `crates/pigeon-relay/src/group/connection/authentication.rs`: `challenge`, `answer`; `group/protocol.rs`: `challenge_transcript`, `verify_challenge`; `group/store/delivery.rs`: `resolve_capability`, `activate`, `can_read`, `can_append`, `replace_capabilities`; `group/store/replaced.rs`: `retire`, `is_replaced`, `can_read_coordinator`; the request gates in `group/connection/session.rs` and `welcome_drop.rs` `deposit`; `crates/pigeon-core/src/group/relay.rs`: `challenge_transcript`; `crates/pigeon-core/src/client/transaction/relay_signing.rs`: `sign_group_relay_challenge`, `sign_group_relay_challenge_at` |
| `only-link-holders-can-request`, `admin-accepts-only-requests-their-signer-made`, `join-request-stays-secret` | `invite_link.pv` `Invite`, `AdminRequest`, and the joiner's request | `identity/group/invite/ticket.rs`: `GroupInviteTicket::new`, `digest`; `invite/intent.rs`: `GroupInviteIntent::create`, `verify`, `intent_transcript`; `invite/inbox.rs`: `GroupInviteInbox::create`, `seal_request`, `open_request` (the consumed request ids); `identity/group/hpke.rs`: `seal`, `KemInbox::open`; `group_invite/inbox.rs`: `stage_create_group_invite`, `stage_start_group_invite_join`, `stage_apply_group_invite_inbox_envelope` (request branch) |
| `joiner-acts-only-on-the-admins-reply` | `invite_link.pv` `AdminRequest` decision and `Joiner` reply | `identity/group/reply.rs`: `GroupInviteReply::create`, `verify`, `transcript`, `check_join_request`, `GroupInviteReplyInbox::open_reply` (the `consumed` flag), `seal_reply`, `reply_aad`; `identity/group/request.rs`: `GroupJoinRequest::create_for_owner`, `verify`; `group_invite/inbox.rs`: `decide_invite_request`; `group_invite/replies.rs`: `stage_apply_group_invite_reply` (the Pending branch), `stage_flush_public_group_invites` |
| `admin-adds-only-requests-it-approved`, `admin-adds-only-the-member-who-asked` | `invite_link.pv` `AdminMaterial` and the joiner's material | `invite/inbox.rs`: `seal_material`, `open_material`; `identity/group/material.rs`: `GroupJoinMaterial::issue_for`, `verify_for_requester`, `GroupMemberKeys::issue`, `verify`; `identity/mls.rs`: `ReservedKeyPackage::issue`, `leaf_binding_for`, `reservation_message`; `group_invite/inbox.rs`: `stage_apply_group_invite_inbox_envelope` (material branch: the `Approved` progress check and the requester check) |
| `joiner-joins-only-the-links-group` | `invite_link.pv` `AdminMaterial` notice and `Joiner` Welcome | `identity/group/welcome.rs`: `seal_welcome`, `open_welcome`; `group_invite/replies.rs`: `invite_welcome_item`, `stage_apply_group_invite_reply` (the Approved branch); `group_welcome.rs`: `stage_fetch_welcome`, `take_fetched_welcome`; `group_join.rs`: `stage_apply_group_welcome`, `settle_invite_join` |
| `root-seed-stays-secret`, `moved-state-stays-secret`, `old-phone-sends-only-to-the-confirmed-new-phone` | `identity_move.pv` `Source` and `Person` | `IdentityMoveChannel.swift`: `complete`, `deriveKeys`, `seal`, `associatedData`; `IdentityMoveCoordinator.swift`: `connected`, `receiveHello` (source branch), `confirmCode`, `advanceAfterConfirmation`, `sendArchiveIfNeeded`; `IdentityMoveArchive.swift`; `SessionManager+IdentityMove.swift`: `prepareIdentityMoveArchive`; `IdentityMoveView.swift`: `codeContent` |
| `new-phone-stages-only-the-confirmed-old-phones-archive`, `new-phone-activates-only-after-the-old-phone-retires` | `identity_move.pv` `Destination`, the end of `Source`, and `Person` | `IdentityMoveChannel.swift`: `accept`, `deriveKeys`, `open`; `IdentityMoveCoordinator.swift`: `receiveHello` (destination branch), `receiveChunk`, `receiveArchiveEnd`, `receiveStaged`, `prepareRetirement`, `receiveRetired`; `IdentityMoveStage.swift`: `stage`, `acceptRetirement`, `activate`, `retirementMessage`, `isValidRetirement`; `IdentityMoveSourceJournal.swift`: `prepare`, `receipt`, `finish`; `PigeonApp.swift`: `retireSourceForMove` |
| `move-frames-keep-direction-and-order` | `identity_move.pv` `seal_frame` and `open_frame` | `IdentityMoveChannel.swift`: `deriveKeys` (one key for each direction), `seal`, `open` (the sequence check), `associatedData` (the direction byte) |
| `reader-opens-only-the-senders-attachment`, `attachment-stays-secret` | `attachments.pv` `Sender`, `Show` | `crates/pigeon-core/src/attachment/chunk.rs`: `AttachmentSealer::new`, `seal`, `AttachmentOpener::open`, `open_all`, `nonce`, `associated_data`; `attachment/mod.rs`: `blob_locator`; `crates/pigeon-client/src/attachment/transfer.rs`: `upload`, `store_on`, `fetch` |
| `app-shows-only-the-senders-attachment` | `attachments.pv` `Show` and `Reader` | `apps/ios/Pigeon/Core/Media/MessageAttachment.swift`: `id(of:)`; `apps/ios/Pigeon/Core/Session/SessionManager+Attachments.swift`: `fetchAttachment` (the `store.contains` shortcut) |
| `relay-stores-a-group-blob-only-for-its-signer`, `only-a-current-capability-stores-a-group-blob` | `attachments.pv` `PutGroup` and `Relay` | `crates/pigeon-core/src/attachment/mod.rs`: `blob_put_transcript`; `crates/pigeon-core/src/client/transaction/relay_signing.rs`: `sign_group_blob_put`; `crates/pigeon-relay/src/blob/connection.rs`: `store`, `authorize`; `crates/pigeon-relay/src/group/protocol.rs`: `blob_put_transcript`, `verify_blob_put`; `group/store/delivery.rs`: `resolve_capability`, `can_append` |
| `relay-serves-only-the-bytes-a-locator-names` | `attachments.pv` `Relay` | `crates/pigeon-relay/src/blob/mod.rs`: `blob_locator`, `Blob::verify`; `blob/connection.rs`: `store`, `get`; `blob/store.rs`: `put` (a stored locator is never replaced), `fetch` |
| `media-store-opens-only-what-it-saved` | `attachments.pv` `MediaStore` | `apps/ios/Pigeon/Core/Storage/MediaStore.swift`: `save`, `segment`, `export`, `data`, `header`, `readSegment`, `associatedData`, `segmentCount` |
| `group-message-names-its-sender` | `message_changes.pv` `GroupMember` receive loop | `crates/pigeon-core/src/group/engine/creation.rs`: `decrypt_application`; `group/message/content.rs`: `decode_content` (the group id and `MemberId::of` checks); `apps/ios/Pigeon/Core/Session/SessionManager+GroupHistory.swift`: `reduce` (the conversation is the event's group id); `GroupEventReducer.swift`: `reduceMessage` |
| `group-change-needs-the-original-sender` | `message_changes.pv` `GroupMember`, the `change` branch, and `change_allowed` | `crates/pigeon-core/src/message_change.rs`: `check_message_change`; `crates/pigeon-core/src/client/transaction/group_messaging/changes.rs`: `change_event`; `GroupConversation+Changes.swift`: `applyEdit`, `applyDeletionForEveryone`, `GroupChatEntry.original`, `reduceChange` |
| `group-read-receipt-names-reader-and-message` | `message_changes.pv` `GroupMember`, the `read_receipt` branch | `group_messaging/changes.rs`: `change_event` (the `original_sender == local_identity` filter); `GroupConversation+Changes.swift`: `recordRead`; `crates/pigeon-client/src/client/changes.rs`: `mark_group_read` |
| `group-delivery-receipt-names-its-sender`, `group-delivery-receipt-counts-only-intended-members` | `message_changes.pv` `GroupMember`, the `delivery_ack` branch | `group_messaging/messages.rs`: the `Acknowledgement` loop and the `pending_group_acknowledgements` it queues on `Text`; `crates/pigeon-core/src/client/transaction/checkpoint.rs`: `apply_delivery_acknowledgement` |
| `direct-change-needs-the-original-sender` | `message_changes.pv` `DirectChat`, the `change` branch (app and terminal), `change_allowed`, and `app_original_sender` | `message_change.rs`: `check_message_change`; `crates/pigeon-client/src/change.rs`: `check`; `SessionManager+MessageChanges.swift`: `recordEdit`, `recordDeletion`, `changeableDirectMessage`, `original`; `apps/ios/Pigeon/Core/History/ChatMessage+History.swift`: `historyID`; `apps/ios/Pigeon/Core/History/SessionManager+History.swift`: `change` (what history says wins); `MessageChanges.swift`: `MessageChangeRule.allows`; `crates/pigeon-cli/src/history_changes.rs`: `received_mut`, `apply_edit`, `apply_delete` |
| `person-change-needs-a-device-of-the-author` | `message_changes.pv` `PersonDevice` | `pairwise/applications.rs`: `stage_receive_payload` (the `from_own_device` check); `crates/pigeon-client/src/client/observed.rs`: `observed`; `client/person_events.rs`: `read_own_copy`; `crates/pigeon-client/src/history/record.rs`: `original`, `verdict`, `target` |
| `person-group-change-needs-a-device-of-the-author` | `message_changes.pv` `PersonGroupDevice` | `group/message/content.rs`: `decode_content`; `client/transaction/group_devices/mod.rs`: `confirmed_person`, `shown_person`; `crates/pigeon-client/src/client/observed.rs`: `observed`; `client/history.rs`: `me_in`; `crates/pigeon-client/src/history/record.rs`: `original` |
| `direct-read-receipt-comes-from-the-chat` | `message_changes.pv` `DirectChat`, the `direct_read` branch | `SessionManager+MessageChanges.swift`: `recordRead`; `history_changes.rs`: `mark_read`; `crates/pigeon-client/src/client/changes.rs`: `direct_change` |
| `direct-delivery-receipt-comes-from-the-recipient` | `message_changes.pv` `DirectChat`, the `direct_ack` branch | `crates/pigeon-core/src/client/transaction/pairwise/applications.rs`: `stage_receive_application`, the `Acknowledgement` branch that clears `pending_outbound` (the `destination == contact.mailbox_address` check), and `stage_repeat_receipt` |
| `seal-key-stays-secret`, `sealed-message-opens-only-in-its-recipients-mailbox`, `relay-cannot-tell-which-chat-sent-a-sealed-message` | `sealed_sender.pv` `Send` and `Receive`; `sealed_sender_unlinkable.pv` | `crates/pigeon-core/src/pairwise/seal.rs`: `seal_key`, `seal`, `open`, `associated_data`; `crates/pigeon-core/src/client/transaction/pairwise/outbound.rs`: `encrypted_item`; `pairwise/inbound.rs`: `stage_receive_sealed`; `crates/pigeon-mesh/src/envelope.rs`: `SessionEnvelope::anonymous` |
| `receiver-names-the-chats-sender`, `user-seals-only-to-a-peer-that-accepts` | `sealed_sender.pv` `Accept` | `pairwise/inbound.rs`: `stage_receive_message` (the `peer_accepts_sealed` update), `reset_seal`; `pairwise/outbound.rs`: the `accepts_sealed` payload field |
| `relay-registers-only-what-its-signer-signed`, `coordination-id-registered-by-its-admin` | `group_coordination.pv` `AdminRegisters` and `RelayRegistration` | `crates/pigeon-relay/src/group/protocol.rs`: `verify_registration`, `registration_transcript`; the `Register` arm of `group/connection/session.rs`; `group/store/registration.rs`: `register_at`; `group/store/mod.rs`: `matches_registration`; `crates/pigeon-core/src/group/relay.rs`: `GroupRelayRegistration::create`, `registration_transcript` |
| `relay-admits-a-new-group-only-for-work-on-it` | `group_coordination.pv` `Solver` and `RelayRegistration` | `group/protocol.rs`: `verify_admission_solution`; the `registration_challenge` handling in the `Register` arm of `group/connection/session.rs`; `crates/pigeon-client/src/group_relay/admission.rs`: `transcript`, `solve` |
| `member-accepts-only-the-coordinators-order`, `accepted-receipt-extends-the-members-chain`, `member-skips-no-change`, `member-starts-where-its-adder-says` | `group_coordination.pv` `Coordinator`, `Adder`, and `Member` | `crates/pigeon-core/src/group/coordinator.rs`: `CoordinatorReceipt::verify`, `receipt_hash`, `CoordinatorChain::accept`, `starting_at`, `coordinator_receipt_transcript`; `crates/pigeon-core/src/group/engine/creation.rs`: `stage_commit`, `join_welcome_from`; `crates/pigeon-core/src/client/transaction/group_policy/membership.rs`: `build_group_addition`; `crates/pigeon-core/src/client/transaction/group_join.rs`: `stage_apply_group_welcome`; `crates/pigeon-core/src/client/transaction/group_policy/coordinator.rs`: `stage_apply_group_coordinator`, `is_unread_coordinator_entry`; `crates/pigeon-relay/src/coordinator/store.rs`: `submit`; `crates/pigeon-client/src/group_relay/coordinator.rs`: `coordinator_key` (where the bound key comes from) |
| `recovery-needs-an-honest-admins-endorsement` | `group_coordination.pv` `Endorser` and `Verifier` | `crates/pigeon-core/src/group/recovery.rs`: `RecoveryProposal::new`, `verify_context`, `RecoveryEndorsement::sign`, `verify`, `RecoveryCertificate::new`, `verify`, `capability_set_hash`; `crates/pigeon-core/src/client/transaction/group_recovery.rs`: `stage_begin_group_recovery`, `stage_apply_group_recovery_proposal`, `try_finalize_group_recovery`, `stage_recover_group`; `crates/pigeon-core/src/group/policy/state.rs`: `can_endorse_recovery`, `roster_hash`; `crates/pigeon-core/src/group/policy/transitions.rs`: `validate_invariants`; `crates/pigeon-core/src/identity/group/material.rs`: `GroupMemberKeys::issue`, `verify`, `member_keys_transcript` |
| `recovery-of-persons-needs-an-honest-admins-endorsement` | `group_coordination.pv` `PersonVerifier` | `crates/pigeon-core/src/group/recovery.rs`: `RecoveryCertificate::verify` (the `person_of` count) |
| `nobody-registers-as-the-unheld-controller` | `group_coordination.pv` `AdminRegistersPersons` | `crates/pigeon-core/src/group/relay.rs`: `unheld_controller`, `GroupRelayRegistration::create` |
| `device-enters-a-group-only-as-its-directory-lists-it`, `person-gains-only-devices-their-owner-added`, `device-leaves-only-by-a-list-that-drops-it`, `group-never-goes-back-to-an-older-list` | `group_devices.pv` `Member`, the list branch | `crates/pigeon-core/src/group/evidence.rs`: `ChangeEvidence::from_proto`; `directory/evidence.rs`: `DeviceEvidence::read`; `group/policy/persons.rs`: `GroupPersons::add`, `follow`, `check_trust`; `group/policy/context.rs`: `require_claimed_accounts`; `client/transaction/group_policy/held.rs`: `stage_hold_group_commit`; `group_devices/requests.rs`: `stage_apply_device_request` |
| `device-enters-only-a-group-it-agreed-to-join` | `group_devices.pv` `Device` and `Member` | `group_devices/joining.rs`: `stage_answer_group_addition`, `issue_join_material`; `group/policy/context.rs`: `require_claimed_accounts` |
| `admins-leave-without-one-only-by-lists-that-drop-them`, `admins-leave-without-one-only-by-newer-lists`, `a-lost-device-does-not-commit-the-takeover` | `lost_admins.pv` `Member` | `group/policy/without_admins.rs`: `loses_admins_to`, `drop_lost_admins`; `group/policy/persons.rs`: `check_trust` |
| `nothing-is-followed-in-the-mailbox-a-group-left` | `lost_admins.pv` `Member` | `group_devices/moving.rs`: `stage_drop_lost_admins`, `stage_register_move`, `submit_registered`, `follow_move`; `group_messaging/messages.rs`: `stage_apply_group_message` |
| `a-member-adds-a-device-back-only-after-its-admins-are-gone` | `lost_admins.pv` `Returning` | `group_readmission.rs`: `readmits_without_admins`, `knows_member`; `group_waiting.rs`: `stage_join_waiting`; `group/policy/without_admins.rs`: `may_have_added` |
| `only-an-older-device-rejects-in-a-group`, `group-rejection-is-the-users-own` | `group_devices.pv` `Device` and `Member`, the rejection branch | `group/evidence.rs`: `DeviceRejection::sign`, `verify`, `is_allowed`; `group/policy/persons.rs`: `GroupPersons::reject`; `group_devices/requests.rs`: `keep_rejection` |
| `recorded-account-is-one-the-peer-named`, `offered-list-is-one-the-peer-attached` | `first_contact.pv` `Adder` and `CardOwner` payloads | `client/transaction/persons/header.rs`: `person_header`, `address`, `stage_receive_header`, `claim`, `stage_offered_list`, `stage_take_offer`; `pairwise/outbound.rs`: `stage_pairwise_payload`, `stage_addressed_payload`; `pairwise/inbound.rs`: `stage_receive_message` |
| `client-accepts-only-lists-its-directory-signed`, `honest-directory-adds-only-the-owners-devices` | `device_list.pv` `Directory`, `Owner`, and `Client` | `crates/pigeon-core/src/directory/list.rs`: `transcript`, `PinnedDirectory::verify`, `HeldList::from_stored`; `client/transaction/persons/lists.rs`: `stage_apply_device_list`, `stage_take_list` |
| `list-never-gives-way-to-an-older-one`, `list-under-the-next-key-is-the-directorys` | `device_list.pv` `Client` | `crates/pigeon-core/src/directory/person.rs`: `ListedPerson::replace`, `start_versions_over`; `directory/list.rs`: `PinnedDirectory::signer_of` |
| `only-an-older-device-rejects`, `rejection-is-the-users-own` | `device_list.pv` `Device` and `Client` | `directory/person.rs`: `Person::reject`, `effective_devices`; `client/transaction/persons/lists.rs`: `stage_reject_device`, `stage_peer_rejection`; `persons/sending.rs`: `stage_tell_rejections`; `pairwise/applications.rs`: `stage_receive_note` |
| `copy-comes-from-a-device-the-owner-added`, `copy-is-what-an-own-device-sent` | `device_list.pv` `Device` and `DeviceReads` | `persons/sending.rs`: `stage_to_own_devices`, `stage_copy`; `persons/waiting.rs`: `stage_send_waiting`; `pairwise/applications.rs`: `stage_receive_application` (the `from_own_device` check) |
| `device-joins-only-an-account-it-named`, `device-joins-only-an-account-that-lists-it` | `device_list.pv` `Device` and `Client` | `directory/person.rs`: `Person::speaks_through`; `client/transaction/persons/mod.rs`: `claimed`, `stage_set_own_account`; `persons/header.rs`: `person_header`, `stage_receive_header`, `stage_join` |
| `device-shows-only-payloads-for-its-account` | `device_list.pv` `DeviceReads` | `client/transaction/persons/header.rs`: `stage_receive_header` |
| `store-learns-no-text`, `removed-device-reads-nothing-under-the-new-key`, `entry-opens-only-under-its-own-name`, `imported-message-is-one-its-sender-sent`, `imported-edit-is-the-senders-own` | `sealed_history.pv` | `crates/pigeon-client/src/history/key.rs`: `EntryKeys::derive`, `encrypt`, `decrypt`; `history/seal.rs`: `seal`, `open`, `associated_data`; `history/fact.rs`: `may_change`; `history/intake.rs`: `import_one`; `history/merge.rs`: `apply_new`; `crates/pigeon-client/src/client/history.rs`: `observe`, `record`; `client/observed.rs`: `observed`, `direct` |
| `store-cannot-tell-which-message-an-entry-is` | `sealed_history_names.pv` | `history/key.rs`: `mac`; `history/seal.rs`: `EntryKeys::name`; `history/fact.rs`: `MessageRef::fact_id`, `HistoryFact::id` |
| `person-approves-only-a-device-they-hold` | `device_approval.pv` `Older`, `New`, and `User` | `crates/pigeon-client/src/client/device_code.rs`: `commitment`, `code`; `approval/handshake.rs`: `start_over`, `say_hello`, `hear_hello`, `hear_challenge`, `hear_reveal`; `approval/mod.rs`: `pending_approvals`, `history_codes`, `approve_history` |
| `old-messages-go-only-to-the-approved-device`, `old-messages-stay-secret`, `new-device-takes-what-its-older-device-gave` | `device_approval.pv` `Older` and `New` | `approval/mod.rs`: `approve_history`, `current_requests`; `approval/transfer.rs`: `sending`, `next_upload`, `tell_of_bundles`, `hear_bundle`, `fetched`; `crates/pigeon-core/src/client/transaction/persons/history_notes.rs`: `stage_tell_device_of_history`; `client/transaction/pairwise/applications.rs`: the `from_own_device` check |
| `backup-store-learns-no-text`, `removed-device-reads-nothing-in-a-later-backup`, `restored-key-is-one-an-own-device-sealed` | `recovery_backup.pv` `KeepCopy` and `Restore` | `crates/pigeon-client/src/history/recovery/key.rs`: `keypair`, `setup`; `recovery/setup.rs`: `seal_copy`, `read`, `open`; `recovery/steps.rs`: `keep_recovery_copy`, `restore_backup`; `crates/pigeon-core/src/identity/backup.rs`: `BackupKeypair::open`, `seal_to_backup` |
| `text-after-a-restore-stays-secret` | `recovery_backup.pv` `Restore` | `recovery/steps.rs`: `restore_backup`, `make_wanted_key`; `history/sync.rs`: `sync` |
| `replaced-recovery-key-opens-nothing-sealed-later`, `only-an-own-device-closes-a-recovery-key` | `recovery_backup.pv` `Close`, `Hear`, and the replacing person | `recovery/state.rs`: `confirm_recovery_key`, `settle_recovery`; `recovery/setup.rs`: `seal_notice`, `notice`; `recovery/steps.rs`: `close_recovery_keys`, `make_wanted_key` |
| `only-a-device-the-user-confirmed-joins`, `device-joins-only-a-person-it-agreed-to` | `linked_devices.pv` `Contact`, `Link` | `directory/linked/wire.rs`: `link_transcript`, `consent_transcript`, `check_signatures`; `client/transaction/persons/linking.rs`: `stage_link_device`, `stage_consent_to_link` |
| `only-the-persons-devices-remove-one`, `removed-device-links-nobody`, `removed-device-never-comes-back`, `removed-device-is-not-believed` | `linked_devices.pv` `Contact`, `Unlink` | `directory/linked/mod.rs`: `stands`, `current`, `takes_word_of`, `merged`, `without`; `persons/linked.rs`: `stage_hear_links`, `stage_merge_links`, `stage_learn_links` |
| `linked-person-is-no-directory-account` | `linked_devices.pv` `DirectoryUser` | `directory/account.rs`: `AccountName::new`, `linked`; `directory/list.rs`: `checked`; `persons/header.rs`: `switches_kind` |
| `device-enters-a-linked-group-only-by-a-confirmed-link`, `device-enters-only-a-linked-group-it-agreed-to-join`, `lone-device-becomes-someones-only-by-its-own-consent` | `linked_groups.pv` `Member`, the first commit | `directory/linked/spoken.rs`: `spoken_transcript`, `SpokenDevices::verify`; `group/policy/persons/linked.rs`: `new_linked`, `followed_linked`; `group/policy/context.rs`: `require_claimed_accounts`; `group_devices/speaking.rs`: `linked_evidence_for` |
| `device-leaves-only-on-its-persons-word`, `lost-owner-leaves-only-on-its-persons-word`, `lost-owner-device-does-not-commit-its-own-removal` | `linked_groups.pv` `Member`, the second commit | `group/policy/persons/linked.rs`: `take`, `followed_linked`, `loses_admins_to`; `group/policy/without_admins.rs`: `drop_lost_admins`; `group_devices/speaking.rs`: `next_statement`, `lost_admin_statements` |
| `only-confirmed-devices-join-after-a-removal`, `removed-device-never-comes-back-to-a-group`, `removed-device-is-nobody-elses-either`, `group-follows-no-word-of-a-removed-device` | `linked_groups.pv` `Member`, the third commit | `directory/linked/graph.rs`: `takes_word_of`, `merged`; `group/policy/persons/linked.rs`: `learn`, `is_former`; `group_readmission.rs`: `has_same_owner`, `knows_removed` |
| `members-upgrade-only-when-the-owners-user-agreed`, `nobody-follows-a-device-known-as-removed` | `group_upgrade.pv` `Member` | `group_upgrade/proof.rs`: `owner_claim`, `prove`, `may_upgrade`; `directory/linked/bare.rs`: `device_word`, `person_named_by`; `group_upgrade/notes.rs`: `stage_take_upgrade_offer`; `persons/linked.rs`: `keep_device_word` |
| `members-join-the-group-that-the-upgrader-made`, `a-device-left-out-learns-nothing-of-the-new-group` | `group_upgrade.pv` `Follow`, `Mover` | `group_upgrade/notes.rs`: `stage_follow_upgrade`, `replaced_group`; `group_upgrade/steps.rs`: `stage_make_new_group`; `group_join.rs` |
| `no-offer-to-an-app-that-cannot-read-it`, `nobody-is-added-without-an-answer` | `group_upgrade.pv` `Mover`, `Update` | `group_upgrade/mod.rs`: `note_reader`, `can_all_read`; `group_upgrade/steps.rs`: `stage_make_upgrade`, `stage_answer_offer`; `group_upgrade/notes.rs`: `stage_take_upgrade_answer` |
| `new-device-agrees-only-to-its-own-person`, `new-device-agrees-to-that-person-id`, `person-links-only-a-device-they-hold-and-that-agreed` | `device_linking.pv` `New`, `Scan`, and `Existing` | `crates/pigeon-client/src/client/device_code.rs`: `commitment`, `code`; `linking/offer.rs`; `linking/mod.rs`: `offer_link`, `scan_link`, `confirm_link`; `linking/codes.rs`: `enter_link_code`; `linking/handshake.rs`: `hear_link_hello`, `hear_link_challenge`, `hear_link_reveal`, `hear_link_consent` |
| `person-links-only-their-own-device-that-scanned`, `new-device-that-scans-its-own-person-agrees-to-that-id` | `device_linking_other_way.pv` `ExistingShows` and `ScanAsNew` | `crates/pigeon-client/src/client/device_code.rs`: `commitment`, `code`; `linking/offer.rs`; `linking/other_way.rs`: `offer_link_as_existing`, `scan_link_as_new`, `hear_link_request`, `say_link_hello`; `linking/codes.rs`: `enter_link_code`; `linking/mod.rs`: `confirm_link`; `linking/handshake.rs`: `hear_link_hello`, `hear_link_challenge`, `hear_link_reveal`, `hear_code_typed`, `hear_link_consent` |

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
- `expected gap, ProVerif says true`: a documented gap is closed. If the
  code now closes it (for the mailbox gap, the challenge transcript names the
  relay), change the row in `formal/properties.tsv` to `property` and update
  `formal/README.md` and the matching section of `docs/SECURITY_MODEL.md`.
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
