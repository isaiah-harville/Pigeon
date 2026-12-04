use prost::Message;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::group::{CoordinatorChain, GroupEngine, GroupId};
use crate::identity::SigningPublicKey;
use crate::storage::{SealedCheckpoint, StorageError};
use crate::wire::{CHECKPOINT_VERSION, MAILBOX_ADDRESS_BYTES, MEMBER_ID_BYTES};
use crate::wire::{
    IDENTITY_KEY_BYTES, MAX_CLIENT_CHECKPOINT_BYTES, MAX_GROUP_INVITE_INTENT_BYTES,
    MAX_GROUP_INVITE_TICKET_BYTES, MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES,
    MAX_PENDING_OUTBOUND_ENTRIES, MAX_STABLE_ID_BYTES, check_version, proto,
};

pub(super) fn encode_message_id(bytes: &[u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(32);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

pub(super) fn decode_message_id(encoded: &str) -> Result<crate::GroupMessageId, Error> {
    if encoded.len() != 32 {
        return Err(Error::MalformedBundle);
    }
    let mut bytes = [0_u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        let offset = index * 2;
        *byte = (hex_nibble(encoded.as_bytes()[offset])? << 4)
            | hex_nibble(encoded.as_bytes()[offset + 1])?;
    }
    Ok(crate::GroupMessageId::from_bytes(bytes))
}

fn hex_nibble(byte: u8) -> Result<u8, Error> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(Error::MalformedBundle),
    }
}

pub(super) fn stored_group(engine: &GroupEngine) -> proto::StoredGroup {
    let policy = engine.policy();
    proto::StoredGroup {
        group_id: engine.group_id().as_bytes().to_vec(),
        owner_identity: policy.owner().to_vec(),
        name: policy.name().to_owned(),
        relay_url: policy.relay_url().to_owned(),
        mesh_enabled: policy.mesh_enabled(),
        epoch: engine.epoch(),
        policy_revision: policy.revision(),
        policy: policy.encode(),
        coordinator_chain: CoordinatorChain::new(
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .encode(),
    }
}

/// Records the KeyPackages a commit consumed, so their join material is not
/// accepted again, keeping only the most recent entries.
pub(super) fn consume_key_packages(
    candidate: &mut proto::ClientCheckpoint,
    hashes: impl IntoIterator<Item = [u8; 32]>,
) {
    candidate
        .consumed_key_package_hashes
        .extend(hashes.into_iter().map(|hash| hash.to_vec()));
    let overflow = candidate
        .consumed_key_package_hashes
        .len()
        .saturating_sub(MAX_PENDING_OUTBOUND_ENTRIES);
    candidate.consumed_key_package_hashes.drain(..overflow);
}

pub(super) fn find_stored_group(
    candidate: &proto::ClientCheckpoint,
    group_id: &[u8],
) -> Result<proto::StoredGroup, Error> {
    candidate
        .groups
        .iter()
        .find(|group| group.group_id == group_id)
        .cloned()
        .ok_or(Error::InvalidKey)
}

pub(super) fn apply_delivery_acknowledgement(
    candidate: &mut proto::ClientCheckpoint,
    group_id: GroupId,
    authenticated_sender: SigningPublicKey,
    original_sender: SigningPublicKey,
    message_id: crate::GroupMessageId,
) -> Result<Option<(proto::GroupDeliveryState, u32, u32)>, Error> {
    let ledger = candidate
        .delivery_ledgers
        .iter_mut()
        .find(|ledger| {
            ledger.group_id.as_slice() == group_id.as_bytes()
                && ledger.message_id.as_slice() == message_id.as_bytes()
        })
        .ok_or(Error::InvalidKey)?;
    if ledger.original_sender_identity.as_slice() != original_sender
        || !ledger
            .intended_identities
            .iter()
            .any(|identity| identity.as_slice() == authenticated_sender)
        || ledger.terminal_state != proto::GroupDeliveryState::Unspecified as i32
    {
        return Err(Error::InvalidSignature);
    }
    if ledger
        .acknowledged_identities
        .iter()
        .any(|identity| identity.as_slice() == authenticated_sender)
    {
        return Ok(None);
    }
    ledger
        .acknowledged_identities
        .push(authenticated_sender.to_vec());
    let delivered =
        u32::try_from(ledger.acknowledged_identities.len()).map_err(|_| Error::Serialization)?;
    let intended =
        u32::try_from(ledger.intended_identities.len()).map_err(|_| Error::Serialization)?;
    let state = if delivered == intended {
        proto::GroupDeliveryState::Delivered
    } else {
        proto::GroupDeliveryState::DeliveredTo
    };
    Ok(Some((state, delivered, intended)))
}

pub(super) fn encode_checkpoint(state: &proto::ClientCheckpoint) -> SealedCheckpoint {
    let bytes = state.encode_to_vec();
    let sha256 = Sha256::digest(&bytes).into();
    SealedCheckpoint {
        generation: state.generation,
        bytes,
        sha256,
    }
}

pub(super) fn decode_checkpoint(
    checkpoint: SealedCheckpoint,
) -> Result<proto::ClientCheckpoint, Error> {
    if checkpoint.bytes.len() > MAX_CLIENT_CHECKPOINT_BYTES
        || Sha256::digest(&checkpoint.bytes).as_slice() != checkpoint.sha256
    {
        return Err(Error::Persistence(StorageError::Corrupt));
    }
    let state = proto::ClientCheckpoint::decode(checkpoint.bytes.as_slice())
        .map_err(|_| Error::Persistence(StorageError::Corrupt))?;
    check_version("client checkpoint", state.version, CHECKPOINT_VERSION)?;
    if state.generation != checkpoint.generation
        || state.applied_command_ids.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .applied_command_ids
            .iter()
            .any(|id| id.is_empty() || id.len() > MAX_STABLE_ID_BYTES)
        || state.groups.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_creations.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.consumed_key_package_hashes.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .consumed_key_package_hashes
            .iter()
            .any(|hash| hash.len() != 32)
        || state.processed_group_messages.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.processed_group_messages.iter().any(|processed| {
            processed.group_id.len() != 32
                || processed.message_id.len() != 16
                || !(processed.sender_identity.is_empty()
                    || processed.sender_identity.len() == IDENTITY_KEY_BYTES)
                || !(processed.ciphertext_hash.is_empty() || processed.ciphertext_hash.len() == 32)
        })
        || state.delivery_ledgers.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.buffered_group_messages.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_mutations.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_additions.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_outbound.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_events.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pairwise_contacts.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pairwise_contacts.iter().any(|contact| {
            contact.member_id.len() != MEMBER_ID_BYTES
                || contact.mailbox_address.len() != MAILBOX_ADDRESS_BYTES
                || !(contact.identity.is_empty() || contact.identity.len() == IDENTITY_KEY_BYTES)
                || !(contact.group_id.is_empty() || contact.group_id.len() == 32)
                || contact.queued.len() > 256
                || contact.queued.iter().any(|queued| {
                    queued.item_id.is_empty() || queued.item_id.len() > MAX_STABLE_ID_BYTES
                })
        })
        || state.pending_group_acknowledgements.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_acknowledgements.iter().any(|pending| {
            pending.group_id.len() != 32
                || pending.original_sender_identity.len() != IDENTITY_KEY_BYTES
                || pending.message_id.len() != 16
        })
        || state.pending_group_leaves.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_welcomes.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_welcomes.iter().any(|kept| {
            kept.group_id.len() != 32
                || kept.welcome.is_empty()
                || kept.welcome.len() > MAX_MLS_OBJECT_BYTES
                || kept.copies.is_empty()
                || kept.copies.len() >= MAX_GROUP_MEMBERS
                || kept.copies.iter().any(|copy| {
                    copy.item_id.is_empty()
                        || copy.item_id.len() > MAX_STABLE_ID_BYTES
                        || copy.destination.len() != IDENTITY_KEY_BYTES
                })
        })
        || state.pending_group_invitations.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_invitations.iter().any(|invitation| {
            invitation.group_id.len() != 32
                || invitation.invitees.len() >= MAX_GROUP_MEMBERS
                || invitation.invitees.iter().any(|invitee| {
                    invitee.identity.len() != IDENTITY_KEY_BYTES
                        || invitee.join_material.is_empty()
                        || invitee.join_material.len() > MAX_MLS_OBJECT_BYTES
                })
                || invitation.unreleased_item_ids.len() > MAX_PENDING_OUTBOUND_ENTRIES
        })
        || state.group_invites.len() > 16
        || state.group_invite_joins.len() > 64
        || state.group_invites.iter().any(|invite| {
            invite.ticket.is_empty()
                || invite.ticket.len() > MAX_GROUP_INVITE_TICKET_BYTES
                || invite.inbox_state.is_empty()
                || invite.inbox_state.len() > 256 * 1024
                || invite.requests.len() > 128
                || invite.requests.iter().any(|request| {
                    request.intent.is_empty()
                        || request.intent.len() > MAX_GROUP_INVITE_INTENT_BYTES
                        || proto::GroupInviteProgress::try_from(request.progress).is_err()
                })
        })
        || state.group_invite_joins.iter().any(|join| {
            join.ticket.is_empty()
                || join.ticket.len() > MAX_GROUP_INVITE_TICKET_BYTES
                || join.request_id.len() != 32
                || (join.reply_inbox_state.is_empty()
                    && join.reply_address.len() != IDENTITY_KEY_BYTES)
                || join.reply_inbox_state.len() > 64 * 1024
                || !(join.reply_address.is_empty()
                    || join.reply_address.len() == IDENTITY_KEY_BYTES)
                || (join.reply_inbox_state.is_empty()
                    && matches!(
                        proto::GroupInviteProgress::try_from(join.progress),
                        Ok(proto::GroupInviteProgress::Pending
                            | proto::GroupInviteProgress::Approved)
                    ))
                || proto::GroupInviteProgress::try_from(join.progress).is_err()
        })
        || state
            .pending_group_leaves
            .iter()
            .any(|pending| pending.group_id.len() != 32)
        || state.consumed_pairwise_envelope_hashes.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .consumed_pairwise_envelope_hashes
            .iter()
            .any(|hash| hash.len() != 32)
        || state.blocked_pairwise_members.len() > crate::wire::MAX_BLOCKED_PAIRWISE_MEMBERS
        || state
            .blocked_pairwise_members
            .iter()
            .any(|member| member.len() != MEMBER_ID_BYTES)
        || state.retired_pairwise_peers.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .retired_pairwise_peers
            .iter()
            .any(|retired| retired.member_id.len() != MEMBER_ID_BYTES)
        || state.deferred_events.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_recoveries.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_recoveries.iter().any(|pending| {
            pending.proposal.is_empty()
                || pending.proposal.len() > MAX_MLS_OBJECT_BYTES
                || pending.endorsements.len() > MAX_GROUP_MEMBERS
                || pending.endorsements.iter().any(|endorsement| {
                    endorsement.is_empty() || endorsement.len() > MAX_MLS_OBJECT_BYTES
                })
        })
        || state.deferred_events.iter().any(|deferred| {
            let waits_for_outbound = !deferred.outbound_item_id.is_empty()
                && deferred.active_capability_id.len() == 32
                && deferred.release_capability_id.is_empty();
            let waits_for_authorization = deferred.outbound_item_id.is_empty()
                && deferred.active_capability_id.is_empty()
                && deferred.release_capability_id.len() == 32;
            deferred.group_id.len() != 32
                || deferred.event.is_none()
                || !(waits_for_outbound || waits_for_authorization)
        })
    {
        return Err(Error::Persistence(StorageError::Corrupt));
    }
    Ok(state)
}
