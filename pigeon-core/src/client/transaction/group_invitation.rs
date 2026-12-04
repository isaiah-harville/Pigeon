//! Creating a group whose Welcomes do not fit one transaction. Creation adds
//! the largest batch of invitees whose effects fit the pending effect budget;
//! the creator then adds each remaining invitee with its own commit, once the
//! host has acknowledged the previous batch's effects.

use super::PigeonClient;
use super::group_creation::CreationEffects;
use crate::Error;
use crate::client::{AppEvent, ClientOutput};
use crate::group::PigeonGroupPolicy;
use crate::identity::{GroupJoinMaterial, IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto};

/// Bounds the bytes the pairwise envelope adds around one Welcome. The
/// envelope carries the Welcome as its ciphertext plus fixed headers, which
/// are far smaller than this.
const PAIRWISE_WRAP_ALLOWANCE_BYTES: usize = 8 * 1024;

/// The pending effect bytes a group creation adds when it welcomes
/// `invitees` members.
pub(super) fn effects_bytes(effects: &CreationEffects, invitees: usize) -> usize {
    prost::Message::encoded_len(&effects.event.inner)
        + effects
            .outbound
            .iter()
            .map(|item| prost::Message::encoded_len(&item.inner))
            .sum::<usize>()
        + invitees * PAIRWISE_WRAP_ALLOWANCE_BYTES
}

/// The largest batch below `measured` whose Welcomes fit in `available`
/// bytes, given that welcoming `measured` invitees produced a Welcome of
/// `welcome_bytes`. A Welcome grows linearly with the member count.
pub(super) fn invitees_that_fit(available: usize, measured: usize, welcome_bytes: usize) -> usize {
    let per_member = welcome_bytes.div_ceil(measured + 1);
    (0..measured)
        .rev()
        .find(|invitees| {
            invitees * (per_member * (invitees + 1) + PAIRWISE_WRAP_ALLOWANCE_BYTES) <= available
        })
        .unwrap_or(0)
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Adds the next pending invitee of every group that is ready for one.
    /// Runs at the end of every transaction, so it resumes wherever a crash
    /// or relaunch left off: a group is ready only when no mutation of it is
    /// in flight and the host has acknowledged the previous batch's effects.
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
            if !invitation_is_ready(candidate, output, invitation) {
                index += 1;
                continue;
            }
            let Some(invitee) =
                next_invitee(&mut candidate.pending_group_invitations[index], &policy)?
            else {
                candidate.pending_group_invitations.remove(index);
                continue;
            };
            let pristine = (
                candidate.clone(),
                output.outbound.len(),
                output.events.len(),
            );
            let staged = GroupJoinMaterial::decode(&invitee.join_material).and_then(|material| {
                self.stage_group_addition(
                    &format!("{command_id}:invitee:{index}"),
                    &stored,
                    policy,
                    &material,
                    candidate,
                    output,
                )
            });
            match staged {
                Ok(()) => index += 1,
                Err(error) if invitee_cannot_be_added(&error) => {
                    *candidate = pristine.0;
                    output.outbound.truncate(pristine.1);
                    output.events.truncate(pristine.2);
                    output.events.push(invitee_not_added_event(
                        format!("{command_id}:invitee-not-added:{}", output.events.len()),
                        &stored,
                        invitee.identity,
                        &error,
                    ));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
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
    if invitees.is_empty() {
        candidate.pending_group_invitations.remove(index);
    }
    removed
}

/// Holds the group's next addition until the previous batch's effects are
/// released, as `execute` releases them on acknowledgement.
pub(super) fn hold_pending_invitees(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    unreleased: &[crate::client::OutboundItem],
) {
    if let Some(invitation) = candidate
        .pending_group_invitations
        .iter_mut()
        .find(|invitation| invitation.group_id == group_id)
    {
        invitation.unreleased_item_ids = unreleased
            .iter()
            .map(|item| item.inner.item_id.clone())
            .collect();
    }
}

/// The errors that reject one invitee's addition, as opposed to the client
/// being unable to act. A rejected invitee is dropped from the pending list,
/// so it cannot block every later transaction, and a `GroupInviteeNotAdded`
/// event tells the creator why.
fn invitee_cannot_be_added(error: &Error) -> bool {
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
    )
}

fn invitee_not_added_event(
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
    let mutating = candidate
        .pending_group_mutations
        .iter()
        .any(|pending| pending.group_id == invitation.group_id)
        || candidate
            .pending_group_additions
            .iter()
            .any(|addition| addition.group_id == invitation.group_id);
    let unreleased = candidate
        .pending_outbound
        .iter()
        .chain(output.outbound.iter().map(|item| &item.inner))
        .any(|item| invitation.unreleased_item_ids.contains(&item.item_id));
    !mutating && !unreleased
}

/// Takes the next invitee who is not already a member, and clears the
/// release gate for the addition about to be staged.
fn next_invitee(
    invitation: &mut proto::PendingGroupInvitation,
    policy: &PigeonGroupPolicy,
) -> Result<Option<proto::PendingGroupInvitee>, Error> {
    invitation.unreleased_item_ids.clear();
    while !invitation.invitees.is_empty() {
        let invitee = invitation.invitees.remove(0);
        let identity = SigningPublicKey::from_bytes(&invitee.identity)?;
        if !policy.members().contains(&identity) {
            return Ok(Some(invitee));
        }
    }
    Ok(None)
}
