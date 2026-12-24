//! Adding a group's invitees in batches, one commit and one Welcome per
//! batch. Creation adds the largest batch that fits; the creator adds the
//! rest in further batches, each once the host has acknowledged the previous
//! batch's effects.

use super::PigeonClient;
use super::group_policy::{StagedAddition, person_here};
use super::group_welcome::{keeps_welcome_for, welcome_drop_bytes};
use super::limits::available_effect_bytes;
use crate::Error;
use crate::client::{AppEvent, ClientOutput};
use crate::directory::DirectoryError;
use crate::group::{PigeonGroupPolicy, PolicyError, admit_member};
use crate::identity::{GroupJoinMaterial, IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::StateStore;
use crate::wire::{MAX_GROUP_CONTENT_BYTES, PROTOCOL_VERSION, proto};

/// Bounds the bytes an outbound coordinator item adds around its commit: the
/// item id, relay URL, destination, and protobuf framing.
pub(super) const COORDINATOR_ITEM_FRAMING_BYTES: usize = 4 * 1024;

/// What a staged batch costs, measured by building it.
pub(super) struct BatchCost {
    pub(super) commit_bytes: usize,
    pub(super) welcome_bytes: usize,
    /// The pending effects the staging transaction itself queues.
    pub(super) effect_bytes: usize,
}

impl BatchCost {
    /// The largest batch, at most `batch`, that this measurement predicts
    /// fits: the commit and the Welcome each fit one MLS object, and the
    /// transaction's effects plus one Welcome copy fit `available`. Every
    /// cost grows with the batch, so scaling by the worst overshoot never
    /// grows it, and a batch that does not fit always shrinks.
    fn fitting(&self, batch: usize, available: usize) -> usize {
        let limits = [
            (self.commit_bytes, MAX_GROUP_CONTENT_BYTES),
            (self.welcome_bytes, MAX_GROUP_CONTENT_BYTES),
            (
                self.effect_bytes + welcome_drop_bytes(self.welcome_bytes),
                available,
            ),
        ];
        if limits.iter().all(|(cost, limit)| cost <= limit) {
            return batch;
        }
        limits
            .iter()
            .map(|(cost, limit)| batch.saturating_mul(*limit) / (*cost).max(1))
            .min()
            .unwrap_or(0)
            .min(batch - 1)
    }
}

/// Builds the largest batch of the first `count` invitees that fits in
/// `available` pending effect bytes, or `None` when not even one does.
pub(super) fn stage_largest_batch<T>(
    count: usize,
    available: usize,
    mut build: impl FnMut(usize) -> Result<(T, BatchCost), Error>,
) -> Result<Option<(usize, T)>, Error> {
    let mut batch = count;
    while batch > 0 {
        let (staged, cost) = build(batch)?;
        let fitting = cost.fitting(batch, available);
        if fitting == batch {
            return Ok(Some((batch, staged)));
        }
        batch = fitting;
    }
    Ok(None)
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Adds the next batch of pending invitees of every group that is ready
    /// for one. Runs at the end of every transaction, so it resumes wherever
    /// a crash or relaunch left off: a group is ready only when no mutation
    /// of it is in flight and the host has acknowledged the previous batch's
    /// effects.
    pub(super) fn stage_add_pending_invitees(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if candidate.pending_group_invitations.is_empty() {
            return Ok(());
        }
        let actor = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let mut index = 0;
        while index < candidate.pending_group_invitations.len() {
            let invitation = &candidate.pending_group_invitations[index];
            let Some(stored) = candidate
                .groups
                .iter()
                .find(|group| group.group_id == invitation.group_id)
                .cloned()
            else {
                candidate.pending_group_invitations.remove(index);
                continue;
            };
            let policy = PigeonGroupPolicy::decode(&stored.policy)?;
            if policy.dissolved() || !policy.is_admin(actor) {
                candidate.pending_group_invitations.remove(index);
                continue;
            }
            if stored.held_commit.is_some() || !invitation_is_ready(candidate, output, invitation) {
                index += 1;
                continue;
            }
            self.stage_move_device_invitees(
                command_id, index, &stored, &policy, actor, candidate, output,
            )?;
            let materials = self.admitted_invitees(
                command_id, index, &stored, &policy, actor, candidate, output,
            )?;
            if materials.is_empty() {
                candidate.pending_group_invitations.remove(index);
                continue;
            }
            let available = available_effect_bytes(candidate, output);
            let staged = stage_largest_batch(materials.len(), available, |batch| {
                let staged = self.build_group_addition(
                    &stored,
                    policy.clone(),
                    candidate,
                    materials[..batch].to_vec(),
                )?;
                let cost = staged.cost();
                Ok((staged, cost))
            });
            let invitation = &mut candidate.pending_group_invitations[index];
            match staged {
                Ok(Some((batch, staged))) => {
                    invitation.in_flight = invitation.invitees.drain(..batch).collect();
                    invitation.unreleased_item_ids.clear();
                    self.stage_group_addition(
                        &format!("{command_id}:invitees:{index}"),
                        &stored,
                        staged,
                        candidate,
                        output,
                    )?;
                }
                Ok(None) => {}
                Err(error) if invitee_cannot_be_added(&error) => {
                    let invitee = invitation.invitees.remove(0);
                    output.events.push(invitee_not_added_event(
                        format!("{command_id}:invitee-not-added:{}", output.events.len()),
                        &stored,
                        invitee.identity,
                        &error,
                    ));
                    continue;
                }
                Err(error) => return Err(error),
            }
            index += 1;
        }
        Ok(())
    }

    /// An invitee whose person joined the group since is one more device of
    /// theirs, which a device change adds.
    #[allow(clippy::too_many_arguments)]
    fn stage_move_device_invitees(
        &self,
        command_id: &str,
        index: usize,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
        actor: SigningPublicKey,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if policy.persons().is_none() {
            return Ok(());
        }
        let invitees = std::mem::take(&mut candidate.pending_group_invitations[index].invitees);
        for invitee in invitees {
            let device = GroupJoinMaterial::decode(&invitee.join_material)
                .and_then(|material| Ok((person_here(policy, &material)?, material)));
            match device {
                Ok((Some(person), material)) => {
                    if !self.keep_material(policy, &person, actor, &material, candidate)? {
                        output.events.push(invitee_not_added_event(
                            format!("{command_id}:invitee-not-added:{}", output.events.len()),
                            stored,
                            invitee.identity,
                            &DirectoryError::NoList.into(),
                        ));
                    }
                }
                _ => candidate.pending_group_invitations[index]
                    .invitees
                    .push(invitee),
            }
        }
        Ok(())
    }

    /// The join material of each pending invitee who can still be added, in
    /// order. An invitee who is already a member is dropped; one whose material
    /// fails a check, or who no longer fits the group, is dropped with a
    /// `GroupInviteeNotAdded` event, so one bad invitee never holds back the
    /// rest of a batch.
    #[allow(clippy::too_many_arguments)]
    fn admitted_invitees(
        &self,
        command_id: &str,
        index: usize,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
        actor: SigningPublicKey,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<Vec<GroupJoinMaterial>, Error> {
        let invitees = std::mem::take(&mut candidate.pending_group_invitations[index].invitees);
        let capacity = policy.max_leaves().saturating_sub(policy.members().len());
        let mut materials = Vec::with_capacity(invitees.len());
        let mut kept = Vec::with_capacity(invitees.len());
        for invitee in invitees {
            if policy
                .members()
                .iter()
                .any(|member| member.as_slice() == invitee.identity)
            {
                continue;
            }
            let admitted = GroupJoinMaterial::decode(&invitee.join_material).and_then(|material| {
                if material.member_identity().as_slice() != invitee.identity {
                    return Err(Error::InvalidSignature);
                }
                if materials.len() == capacity {
                    return Err(Error::GroupPolicy(PolicyError::InvalidRoster));
                }
                admit_member(policy, actor, &material)?;
                if policy.persons().is_some() {
                    let material = std::slice::from_ref(&material);
                    self.evidence_for(candidate, policy.directory(), material)?;
                }
                Ok(material)
            });
            match admitted {
                Ok(material) => {
                    materials.push(material);
                    kept.push(invitee);
                }
                Err(error) if invitee_cannot_be_added(&error) => {
                    output.events.push(invitee_not_added_event(
                        format!("{command_id}:invitee-not-added:{}", output.events.len()),
                        stored,
                        invitee.identity,
                        &error,
                    ));
                }
                Err(error) => return Err(error),
            }
        }
        candidate.pending_group_invitations[index].invitees = kept;
        Ok(materials)
    }
}

/// Whether a commit that changes the group could be made now.
pub(super) fn is_group_free(candidate: &proto::ClientCheckpoint, group_id: &[u8]) -> bool {
    !candidate
        .pending_group_mutations
        .iter()
        .any(|pending| pending.group_id == group_id)
}

/// Drops `subject` from the group's pending invitees. Returns whether it
/// was one.
pub(super) fn remove_pending_invitee(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    subject: &[u8],
) -> bool {
    let Some(index) = candidate
        .pending_group_invitations
        .iter()
        .position(|invitation| invitation.group_id == group_id)
    else {
        return false;
    };
    let invitees = &mut candidate.pending_group_invitations[index].invitees;
    let before = invitees.len();
    invitees.retain(|invitee| invitee.identity != subject);
    let removed = invitees.len() < before;
    if invitees.is_empty()
        && candidate.pending_group_invitations[index]
            .in_flight
            .is_empty()
    {
        candidate.pending_group_invitations.remove(index);
    }
    removed
}

/// Settles the group's in-flight batch once its commit resolves. When the
/// commit landed, its invitees are members. When another admin's commit took
/// the epoch, they go back to the front of the queue for the next batch.
pub(super) fn settle_in_flight_invitees(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    landed: bool,
) {
    if let Some(invitation) = candidate
        .pending_group_invitations
        .iter_mut()
        .find(|invitation| invitation.group_id == group_id)
    {
        let in_flight = std::mem::take(&mut invitation.in_flight);
        if !landed {
            invitation.invitees.splice(0..0, in_flight);
        }
    }
}

/// Holds the group's next batch until `unreleased` items, the previous
/// batch's effects and Welcome copies, are acknowledged.
pub(super) fn hold_pending_invitees(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    unreleased: Vec<String>,
) {
    if let Some(invitation) = candidate
        .pending_group_invitations
        .iter_mut()
        .find(|invitation| invitation.group_id == group_id)
    {
        invitation.unreleased_item_ids = unreleased;
    }
}

/// The errors that reject an invitee's addition, as opposed to the client
/// being unable to act. A rejected invitee is dropped from the pending list,
/// so it cannot block every later transaction, and a `GroupInviteeNotAdded`
/// event tells the creator why.
pub(super) fn invitee_cannot_be_added(error: &Error) -> bool {
    matches!(
        error,
        Error::InvalidKey
            | Error::InvalidSignature
            | Error::MalformedBundle
            | Error::Serialization
            | Error::UnsupportedVersion { .. }
            | Error::UnsupportedCiphersuite(_)
            | Error::ResourceLimit(_)
            | Error::GroupPolicy(_)
            | Error::Mls(_)
            | Error::Directory(_)
    )
}

pub(super) fn invitee_not_added_event(
    event_id: String,
    stored: &proto::StoredGroup,
    invitee_identity: Vec<u8>,
    error: &Error,
) -> AppEvent {
    AppEvent {
        inner: proto::AppEvent {
            version: PROTOCOL_VERSION,
            event_id,
            body: Some(proto::app_event::Body::GroupInviteeNotAdded(
                proto::GroupInviteeNotAdded {
                    group_id: stored.group_id.clone(),
                    invitee_identity,
                    reason: error.to_string(),
                    epoch: stored.epoch,
                },
            )),
        },
    }
}

fn invitation_is_ready(
    candidate: &proto::ClientCheckpoint,
    output: &ClientOutput,
    invitation: &proto::PendingGroupInvitation,
) -> bool {
    let unreleased = candidate
        .pending_outbound
        .iter()
        .chain(output.outbound.iter().map(|item| &item.inner))
        .any(|item| invitation.unreleased_item_ids.contains(&item.item_id));
    is_group_free(candidate, &invitation.group_id)
        && !unreleased
        && !keeps_welcome_for(candidate, &invitation.group_id)
}

impl StagedAddition {
    fn cost(&self) -> BatchCost {
        let commit_bytes = self.pending.commit().len() + self.evidence.encoded_len();
        BatchCost {
            commit_bytes,
            welcome_bytes: self.pending.welcome().map_or(0, <[u8]>::len),
            effect_bytes: commit_bytes + COORDINATOR_ITEM_FRAMING_BYTES,
        }
    }
}
