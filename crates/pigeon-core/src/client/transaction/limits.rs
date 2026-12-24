// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What one checkpoint may hold, checked by the same code when a transaction
//! saves it and when a launch loads it.
//!
//! A checkpoint is well formed or it is corrupt, on both sides. How much it
//! holds is bounded where it grows: a transaction may not push a count past
//! its limit, but a checkpoint that is already past one still loads and can
//! still shrink, so a client is never locked out of its own state. Decoding
//! stays bounded by [`MAX_LOADED_CHECKPOINT_BYTES`].

use std::collections::HashSet;

use prost::Message;

use crate::Error;
use crate::client::ClientOutput;
use crate::storage::{StorageError, StoredCheckpoint};
use crate::wire::{
    IDENTITY_KEY_BYTES, MAILBOX_ADDRESS_BYTES, MAX_BLOCKED_PAIRWISE_MEMBERS,
    MAX_CLIENT_CHECKPOINT_BYTES, MAX_GROUP_INVITE_INTENT_BYTES, MAX_GROUP_INVITE_TICKET_BYTES,
    MAX_GROUP_MEMBERS, MAX_LOADED_CHECKPOINT_BYTES, MAX_MLS_OBJECT_BYTES, MAX_PENDING_EFFECT_BYTES,
    MAX_PENDING_OUTBOUND_ENTRIES, MAX_REQUEST_EFFECT_BYTES, MAX_REQUEST_EFFECT_ENTRIES,
    MAX_STABLE_ID_BYTES, MEMBER_ID_BYTES, proto,
};

/// Whether a command is bound by the growth limits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Growth {
    Limited,
    /// The command frees state, or asks a group to, so it works on a full
    /// client. Each one adds at most a fixed amount per group or contact.
    Frees,
}

impl Growth {
    pub(super) fn of(command: &proto::client_command::Body) -> Self {
        use proto::GroupPolicyChangeKind::{Dissolved, MemberLeft, MemberRemoved};
        use proto::client_command::Body;
        let frees = match command {
            Body::AcknowledgeEffects(_)
            | Body::ConfirmGroupRelayAuthorization(_)
            | Body::RemovePairwiseContact(_)
            | Body::UnblockPairwiseContact(_)
            | Body::RemovePerson(_)
            | Body::UnblockPerson(_)
            | Body::RejectDevice(_)
            | Body::UnlinkDevice(_)
            | Body::SyncGroupDevices(_)
            | Body::RefuseGroupCommit(_)
            | Body::CloseFormerGroupMailbox(_)
            | Body::SetPairwiseRelationship(_)
            | Body::RevokeGroupInvite(_)
            | Body::CancelGroupUpgrade(_)
            | Body::RefreshGroupInvites(_) => true,
            Body::ChangeGroupPolicy(change) => {
                matches!(change.kind(), MemberLeft | MemberRemoved | Dissolved)
            }
            _ => false,
        };
        if frees { Self::Frees } else { Self::Limited }
    }
}

/// Refuses `next` when it could not be loaded again or grew past a limit from
/// `previous`.
pub(super) fn check_next(
    previous: &proto::ClientCheckpoint,
    next: &proto::ClientCheckpoint,
    growth: Growth,
) -> Result<(), Error> {
    if !is_well_formed(next) {
        return Err(Error::Serialization);
    }
    let bytes = next.encoded_len();
    if bytes > MAX_LOADED_CHECKPOINT_BYTES {
        return Err(Error::ClientFull("stored bytes"));
    }
    if growth == Growth::Limited {
        check_growth(previous, next, bytes)?;
    }
    Ok(())
}

pub(super) fn open_checkpoint(
    checkpoint: StoredCheckpoint,
) -> Result<proto::ClientCheckpoint, Error> {
    let state = checkpoint.into_state(MAX_LOADED_CHECKPOINT_BYTES)?;
    if !is_well_formed(&state) {
        return Err(StorageError::Corrupt.into());
    }
    Ok(state)
}

type Count = fn(&proto::ClientCheckpoint) -> usize;

/// Lists a transaction may grow to at most `MAX_PENDING_OUTBOUND_ENTRIES`.
const COUNTED: [(&str, Count); 13] = [
    ("groups", |state| state.groups.len()),
    ("contacts", |state| state.pairwise_contacts.len()),
    ("device lists", |state| state.persons.len()),
    ("groups being created", |state| {
        state.pending_group_creations.len()
    }),
    ("pending group changes", |state| {
        state.pending_group_mutations.len()
    }),
    ("pending group additions", |state| {
        state.pending_group_additions.len()
    }),
    ("pending group invitations", |state| {
        state.pending_group_invitations.len()
    }),
    ("pending group device changes", |state| {
        state.pending_group_devices.len()
    }),
    ("pending group leaves", |state| {
        state.pending_group_leaves.len()
    }),
    ("pending group Welcomes", |state| {
        state.pending_group_welcomes.len()
    }),
    ("waiting group Welcomes", |state| {
        state.waiting_group_welcomes.len()
    }),
    ("groups that upgrade", |state| {
        state.pending_group_upgrades.len()
    }),
    ("pending group recoveries", |state| {
        state.pending_group_recoveries.len()
    }),
];

fn check_growth(
    previous: &proto::ClientCheckpoint,
    next: &proto::ClientCheckpoint,
    next_bytes: usize,
) -> Result<(), Error> {
    for (name, count) in &COUNTED {
        if count(next) > MAX_PENDING_OUTBOUND_ENTRIES.max(count(previous)) {
            return Err(Error::ClientFull(name));
        }
    }
    let used = EffectUse::of(next);
    let before = EffectUse::of(previous);
    if used
        .shared
        .exceeds(&before.shared.at_least(&SHARED_EFFECTS))
    {
        return Err(Error::ClientFull("pending effects"));
    }
    if used
        .requests
        .exceeds(&before.requests.at_least(&REQUEST_EFFECTS))
    {
        return Err(REQUESTS_FULL);
    }
    if next_bytes > MAX_CLIENT_CHECKPOINT_BYTES && next_bytes > previous.encoded_len() {
        return Err(Error::ClientFull("stored bytes"));
    }
    Ok(())
}

/// Too many people this user has not answered are waiting. A stranger's
/// message is refused for good with it, so strangers cannot fill the mailbox.
pub(super) const REQUESTS_FULL: Error = Error::ResourceLimit("incoming message requests");

/// Effects the host has not acknowledged. An event held back is counted with
/// the pending events it will join, so releasing it is not growth.
#[derive(Clone, Copy, Default)]
struct Effects {
    outbound: usize,
    events: usize,
    bytes: usize,
}

const SHARED_EFFECTS: Effects = Effects {
    outbound: MAX_PENDING_OUTBOUND_ENTRIES,
    events: MAX_PENDING_OUTBOUND_ENTRIES,
    bytes: MAX_PENDING_EFFECT_BYTES,
};

/// What incoming message requests may hold, all together, apart from
/// [`SHARED_EFFECTS`], so strangers never use what contacts and groups need.
const REQUEST_EFFECTS: Effects = Effects {
    outbound: MAX_REQUEST_EFFECT_ENTRIES,
    events: MAX_REQUEST_EFFECT_ENTRIES,
    bytes: MAX_REQUEST_EFFECT_BYTES,
};

impl Effects {
    fn exceeds(&self, bound: &Self) -> bool {
        self.outbound > bound.outbound || self.events > bound.events || self.bytes > bound.bytes
    }

    fn at_least(&self, limit: &Self) -> Self {
        Self {
            outbound: self.outbound.max(limit.outbound),
            events: self.events.max(limit.events),
            bytes: self.bytes.max(limit.bytes),
        }
    }
}

struct EffectUse {
    shared: Effects,
    requests: Effects,
}

impl EffectUse {
    fn of(state: &proto::ClientCheckpoint) -> Self {
        Self::counting(state, &[], &[])
    }

    fn counting(
        state: &proto::ClientCheckpoint,
        staged_outbound: &[crate::client::OutboundItem],
        staged_events: &[crate::client::AppEvent],
    ) -> Self {
        let requesters = Requesters::of(state);
        let mut used = Self {
            shared: Effects::default(),
            requests: Effects::default(),
        };
        for item in state
            .pending_outbound
            .iter()
            .chain(staged_outbound.iter().map(|item| &item.inner))
        {
            let budget = if requesters.are_sent(item) {
                &mut used.requests
            } else {
                &mut used.shared
            };
            budget.outbound += 1;
            budget.bytes += item.encoded_len();
        }
        for event in state
            .pending_events
            .iter()
            .chain(staged_events.iter().map(|event| &event.inner))
        {
            let budget = if requesters.sent(event) {
                &mut used.requests
            } else {
                &mut used.shared
            };
            budget.events += 1;
            budget.bytes += event.encoded_len();
        }
        used.shared.events += state.deferred_events.len();
        used.shared.bytes += state
            .deferred_events
            .iter()
            .map(Message::encoded_len)
            .sum::<usize>();
        used
    }
}

/// The people whose message request this user has not answered.
struct Requesters<'a> {
    mailboxes: HashSet<&'a [u8]>,
    members: HashSet<&'a [u8]>,
}

impl<'a> Requesters<'a> {
    fn of(state: &'a proto::ClientCheckpoint) -> Self {
        let waiting = || {
            state.pairwise_contacts.iter().filter(|contact| {
                contact.relationship == proto::PairwiseRelationship::IncomingRequest as i32
            })
        };
        Self {
            mailboxes: waiting()
                .map(|contact| contact.mailbox_address.as_slice())
                .collect(),
            members: waiting()
                .map(|contact| contact.member_id.as_slice())
                .collect(),
        }
    }

    fn are_sent(&self, item: &proto::OutboundItem) -> bool {
        item.kind == proto::OutboundKind::Pairwise as i32
            && self.mailboxes.contains(item.destination.as_slice())
    }

    fn sent(&self, event: &proto::AppEvent) -> bool {
        matches!(
            &event.body,
            Some(proto::app_event::Body::DirectApplicationReceived(received))
                if self.members.contains(received.sender_member_id.as_slice())
        )
    }
}

/// The bytes `output` may still add to the effects contacts and groups share.
pub(super) fn available_effect_bytes(
    candidate: &proto::ClientCheckpoint,
    output: &ClientOutput,
) -> usize {
    let used = EffectUse::counting(candidate, &output.outbound, &output.events);
    MAX_PENDING_EFFECT_BYTES.saturating_sub(used.shared.bytes)
}

/// Whether every stored object has the shape this client writes, and the lists
/// it trims to a fixed length are within it.
fn is_well_formed(state: &proto::ClientCheckpoint) -> bool {
    !(state.applied_command_ids.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .applied_command_ids
            .iter()
            .any(|id| id.is_empty() || id.len() > MAX_STABLE_ID_BYTES)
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
        || state.pairwise_contacts.iter().any(|contact| {
            contact.member_id.len() != MEMBER_ID_BYTES
                || contact.mailbox_address.len() != MAILBOX_ADDRESS_BYTES
                || !(contact.identity.is_empty() || contact.identity.len() == IDENTITY_KEY_BYTES)
                || !(contact.group_id.is_empty() || contact.group_id.len() == 32)
                || contact.queued.len() > super::persons::MAX_WAITING
                || contact.queued.iter().any(|queued| {
                    queued.item_id.is_empty() || queued.item_id.len() > MAX_STABLE_ID_BYTES
                })
        })
        || !super::persons::are_well_formed(state)
        || !super::group_upgrade::are_well_formed(state)
        || !state
            .pending_group_devices
            .iter()
            .all(super::group_devices::is_well_formed)
        || !state
            .groups
            .iter()
            .all(|group| super::group_devices::are_well_formed(&group.former_mailboxes))
        || state.pending_group_acknowledgements.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state.pending_group_acknowledgements.iter().any(|pending| {
            pending.group_id.len() != 32
                || pending.original_sender_identity.len() != IDENTITY_KEY_BYTES
                || pending.message_id.len() != 16
        })
        || !state
            .pending_group_welcomes
            .iter()
            .all(super::group_welcome::is_valid_kept_welcome)
        || !state
            .waiting_group_welcomes
            .iter()
            .all(super::group_waiting::is_valid_waiting)
        || state.pending_group_invitations.iter().any(|invitation| {
            invitation.group_id.len() != 32
                || invitation.invitees.len() >= MAX_GROUP_MEMBERS
                || invitation.in_flight.len() >= MAX_GROUP_MEMBERS
                || invitation
                    .invitees
                    .iter()
                    .chain(&invitation.in_flight)
                    .any(|invitee| {
                        invitee.identity.len() != IDENTITY_KEY_BYTES
                            || invitee.join_material.is_empty()
                            || invitee.join_material.len() > MAX_MLS_OBJECT_BYTES
                    })
                || invitation.unreleased_item_ids.len() > MAX_PENDING_OUTBOUND_ENTRIES
        })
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
        || state.pending_group_leaves.iter().any(|pending| {
            pending.group_id.len() != 32 || pending.proposal.len() > MAX_MLS_OBJECT_BYTES
        })
        || state.consumed_pairwise_envelope_hashes.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .consumed_pairwise_envelope_hashes
            .iter()
            .any(|hash| hash.len() != 32)
        || state.blocked_pairwise_members.len() > MAX_BLOCKED_PAIRWISE_MEMBERS
        || state
            .blocked_pairwise_members
            .iter()
            .any(|member| member.len() != MEMBER_ID_BYTES)
        || state.retired_pairwise_peers.len() > MAX_PENDING_OUTBOUND_ENTRIES
        || state
            .retired_pairwise_peers
            .iter()
            .any(|retired| retired.member_id.len() != MEMBER_ID_BYTES)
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
        }))
}
