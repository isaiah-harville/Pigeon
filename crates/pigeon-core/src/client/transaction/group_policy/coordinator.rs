use prost::Message;

use super::events::{decode_event, policy_changed_events};
use super::membership::{
    action_from_change, cancel_invitations, coordinator_fork_event, coordinator_submission,
    pending_group_mutation,
};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{
    find_open_group, find_stored_group, open_mls, save_mls,
};
use crate::client::transaction::group_devices::{
    follow_move, plan_introduction, requesters_of, settle_group_devices, still_members,
};
use crate::client::transaction::group_invitation::{
    hold_pending_invitees, settle_in_flight_invitees,
};
use crate::client::transaction::group_welcome::keep_group_welcome;
use crate::client::{AppEvent, ClientCommand, ClientOutput, OutboundItem};
use crate::group::{
    ChangeEvidence, CoordinatorChain, CoordinatorChainError, CoordinatorReceipt, GroupApplication,
    GroupEngine, GroupMutationCandidate, GroupRelayControl, PigeonGroupPolicy, RecoveryCertificate,
    RecoveryControlKind, RecoveryProposal, relay_capability_id,
};
use crate::identity::{IdentityPurpose, MemberId, SecureIdentity};
use crate::storage::{MlsScope, StateStore};
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Whether `command` holds the next entry a group has to read. Hosts name an
    /// entry by its place, and a member who is added again may read one again.
    pub(in crate::client::transaction) fn is_unread_coordinator_entry(
        &self,
        command: &ClientCommand,
    ) -> bool {
        let Ok(proto::client_command::Body::ApplyInbound(inbound)) = command.body() else {
            return false;
        };
        if inbound.kind != proto::OutboundKind::GroupCoordinator as i32 {
            return false;
        }
        let Ok((receipt, _)) = CoordinatorReceipt::decode_candidate(&inbound.payload) else {
            return false;
        };
        self.state.groups.iter().any(|stored| {
            let Ok(policy) = PigeonGroupPolicy::decode(&stored.policy) else {
                return false;
            };
            policy.coordination_id() == receipt.coordination_id
                && CoordinatorChain::decode(
                    &stored.coordinator_chain,
                    policy.coordination_id(),
                    policy.coordinator_public_key(),
                )
                .is_ok_and(|chain| chain.awaits(&receipt))
        })
    }

    pub(in crate::client::transaction) fn stage_apply_group_coordinator(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let (receipt, opaque_candidate) = CoordinatorReceipt::decode_candidate(&inbound.payload)
            .map_err(|_| Error::InvalidSignature)?;
        let mutation = GroupMutationCandidate::decode(&opaque_candidate)?;
        let recovery = mutation
            .recovery_certificate()
            .map(RecoveryCertificate::decode)
            .transpose()
            .map_err(|_| Error::InvalidSignature)?;
        let group_index = candidate
            .groups
            .iter()
            .position(|stored| {
                recovery.as_ref().map_or_else(
                    || {
                        PigeonGroupPolicy::decode(&stored.policy)
                            .is_ok_and(|policy| policy.coordination_id() == receipt.coordination_id)
                    },
                    |certificate| {
                        stored.group_id.as_slice() == certificate.proposal().group_id().as_slice()
                    },
                )
            })
            .ok_or(Error::InvalidKey)?;
        let stored = candidate.groups[group_index].clone();
        let prior = PigeonGroupPolicy::decode(&stored.policy)?;
        let evidence = if let Some(persons) = prior.persons() {
            mutation.evidence(persons, self.directory.as_ref())?
        } else {
            ChangeEvidence::default()
        };
        let prior_chain = CoordinatorChain::decode(
            &stored.coordinator_chain,
            prior.coordination_id(),
            prior.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        if recovery.is_some() && receipt.coordination_id == prior.coordination_id() {
            let mut replay_chain = prior_chain.clone();
            match replay_chain.accept(&receipt, &opaque_candidate) {
                Ok(false) => return Ok(()),
                Err(CoordinatorChainError::Fork) => {
                    candidate.groups[group_index].coordinator_chain = replay_chain.encode();
                    output
                        .events
                        .push(coordinator_fork_event(command_id, &stored, &receipt));
                    return Ok(());
                }
                Ok(true) | Err(_) => return Err(Error::InvalidSignature),
            }
        }
        let recovery_receipt_head = recovery.as_ref().map(|_| prior_chain.receipt_head());
        let mut chain = if let Some(certificate) = &recovery {
            certificate
                .verify(&prior, stored.epoch, prior_chain.receipt_head())
                .map_err(|_| Error::InvalidSignature)?;
            let replacement = certificate.proposal().replacement();
            if receipt.coordination_id != replacement.coordination_id {
                return Err(Error::InvalidSignature);
            }
            CoordinatorChain::new(replacement.coordination_id, replacement.public_key)
        } else {
            prior_chain
        };
        if recovery.is_some() && receipt.claimed_base_epoch != stored.epoch {
            return Err(Error::InvalidSignature);
        }
        match chain.accept(&receipt, &opaque_candidate) {
            Ok(false) => return Ok(()),
            Ok(true) => {}
            Err(CoordinatorChainError::Fork) => {
                candidate.groups[group_index].coordinator_chain = chain.encode();
                output
                    .events
                    .push(coordinator_fork_event(command_id, &stored, &receipt));
                return Ok(());
            }
            Err(_) => return Err(Error::InvalidSignature),
        }
        if receipt.claimed_base_epoch < stored.epoch {
            candidate.groups[group_index].coordinator_chain = chain.encode();
            return Ok(());
        }
        if receipt.claimed_base_epoch != stored.epoch {
            return Err(Error::InvalidSignature);
        }
        let pending_index = candidate
            .pending_group_mutations
            .iter()
            .position(|pending| pending.group_id == stored.group_id);
        let pending = pending_index.map(|index| candidate.pending_group_mutations[index].clone());
        if pending
            .as_ref()
            .is_some_and(|pending| pending.base_epoch != stored.epoch)
        {
            return Err(Error::InvalidSignature);
        }
        let canonical_is_local = pending.as_ref().is_some_and(|pending| {
            pending.coordinator_candidate == opaque_candidate && pending.commit == mutation.commit()
        });
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let mut engine = if let Some(pending) = pending.as_ref().filter(|_| canonical_is_local) {
            let next_policy = PigeonGroupPolicy::decode(&pending.next_policy)?;
            let event = decode_event(pending, next_policy.revision())?;
            if let Some(certificate) = &recovery {
                GroupEngine::restore_recovery_pending(
                    &mls_storage,
                    prior.clone(),
                    stored.epoch,
                    pending.commit.clone(),
                    next_policy,
                    event,
                    certificate,
                )?
            } else {
                GroupEngine::restore_pending(
                    &mls_storage,
                    prior.clone(),
                    stored.epoch,
                    pending.commit.clone(),
                    next_policy,
                    event,
                    &evidence.devices,
                )?
            }
        } else {
            let mut engine = GroupEngine::restore(&mls_storage, prior.clone(), stored.epoch)?;
            if pending.is_some() {
                engine.discard_pending_commit(&mls_storage)?;
            }
            engine
        };
        let recovery_broadcast = if recovery.is_some() && canonical_is_local {
            Some(engine.encrypt_application(
                &self.identity,
                &mut mls_storage,
                GroupApplication::recovery_control(
                    RecoveryControlKind::Candidate,
                    None,
                    inbound.payload.clone(),
                ),
            )?)
        } else {
            None
        };
        let held = held_proposals(candidate, pending.as_ref(), &stored.group_id)?;
        let event =
            if let (Some(certificate), Some(receipt_head)) = (&recovery, recovery_receipt_head) {
                engine.merge_recovery_candidate(
                    &mut mls_storage,
                    &mutation,
                    certificate,
                    receipt_head,
                    &held,
                )?
            } else {
                engine.merge_canonical_with(&mut mls_storage, &mutation, &evidence, &held)?
            };
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        self.stage_renew_group_leave(command_id, &mut engine, &mut mls_storage, candidate, output)?;
        let relay_control = if recovery.is_none()
            && canonical_is_local
            && prior.commits_requests(local_identity)
            && engine.policy().coordination_id() == prior.coordination_id()
        {
            GroupRelayControl::for_transition_with_lists(
                &prior,
                engine.policy(),
                stored.epoch,
                engine.epoch(),
                &event,
                &evidence.devices,
            )?
        } else {
            None
        };
        if !engine.policy().members().contains(&local_identity) {
            engine.delete(&mls_storage)?;
        }
        save_mls(candidate, &mls_storage)?;
        let mut updated = crate::client::transaction::checkpoint::stored_group(&engine);
        updated.former_mailboxes = stored.former_mailboxes.clone();
        updated.shown_member_ids = still_members(&stored.shown_member_ids, engine.policy());
        if recovery.is_none() && engine.policy().coordination_id() != prior.coordination_id() {
            follow_move(
                &stored,
                &prior,
                local_identity,
                inbound.now_ms,
                candidate,
                &mut updated,
            )?;
        } else {
            updated.coordinator_chain = chain.encode();
        }
        candidate.groups[group_index] = updated;
        if let Some(index) = pending_index {
            let settled = candidate.pending_group_mutations.remove(index);
            if !canonical_is_local {
                drop_submission(candidate, &settled)?;
            }
            settle_in_flight_invitees(candidate, &stored.group_id, canonical_is_local);
        }
        let first_effect = output.outbound.len();
        let mut retained_recoveries = Vec::with_capacity(candidate.pending_group_recoveries.len());
        for pending_recovery in candidate.pending_group_recoveries.drain(..) {
            let proposal = RecoveryProposal::decode(&pending_recovery.proposal)
                .map_err(|_| Error::InvalidSignature)?;
            if proposal.group_id() != *prior.group_id().as_bytes() {
                retained_recoveries.push(pending_recovery);
            }
        }
        candidate.pending_group_recoveries = retained_recoveries;
        if let Some(ciphertext) = recovery_broadcast {
            output.outbound.push(OutboundItem {
                inner: proto::OutboundItem {
                    item_id: format!("{command_id}:recovery-candidate"),
                    kind: proto::OutboundKind::GroupMessage as i32,
                    relay_url: stored.relay_url.clone(),
                    destination: prior.coordination_id().to_vec(),
                    payload: ciphertext.encode(),
                    ..Default::default()
                },
            });
        }
        self.stage_follow_group_change(command_id, engine.policy(), evidence, candidate, output)?;
        let app_events = policy_changed_events(command_id, &prior, &engine, &event);
        if let Some(control) = relay_control {
            let item_id = format!("{command_id}:relay-control");
            let active_public_key = prior
                .member_capability_key(local_identity)
                .ok_or(Error::InvalidKey)?;
            let active_capability_id = relay_capability_id(
                *engine.group_id().as_bytes(),
                prior.coordination_id(),
                stored.epoch,
                prior.revision(),
                prior.roster_hash(),
                active_public_key,
            );
            candidate
                .deferred_events
                .extend(app_events.into_iter().map(|event| proto::DeferredAppEvent {
                    outbound_item_id: item_id.clone(),
                    group_id: engine.group_id().as_bytes().to_vec(),
                    active_capability_id: active_capability_id.to_vec(),
                    event: Some(event),
                    release_capability_id: Vec::new(),
                }));
            output.outbound.push(OutboundItem {
                inner: proto::OutboundItem {
                    item_id,
                    kind: proto::OutboundKind::GroupRelayControl as i32,
                    relay_url: prior.relay_url().to_owned(),
                    destination: prior.coordination_id().to_vec(),
                    payload: control.encode(),
                    ..Default::default()
                },
            });
        } else if engine.policy().members().contains(&local_identity)
            && !engine.policy().dissolved()
        {
            let capability_public_key = engine
                .policy()
                .member_capability_key(local_identity)
                .ok_or(Error::InvalidKey)?;
            let release_capability_id = relay_capability_id(
                *engine.group_id().as_bytes(),
                engine.policy().coordination_id(),
                engine.epoch(),
                engine.policy().revision(),
                engine.policy().roster_hash(),
                capability_public_key,
            );
            candidate
                .deferred_events
                .extend(app_events.into_iter().map(|event| proto::DeferredAppEvent {
                    outbound_item_id: String::new(),
                    group_id: engine.group_id().as_bytes().to_vec(),
                    active_capability_id: Vec::new(),
                    event: Some(event),
                    release_capability_id: release_capability_id.to_vec(),
                }));
        } else {
            output
                .events
                .extend(app_events.into_iter().map(|inner| AppEvent { inner }));
        }
        let requesters = pending.as_ref().map_or_else(Vec::new, |pending| {
            requesters_of(
                candidate,
                &stored.group_id,
                &pending.welcome_destinations,
                local_identity,
            )
        });
        settle_group_devices(candidate, engine.policy());
        let added: Vec<_> = event.subjects.iter().map(MemberId::of).collect();
        plan_introduction(candidate, engine.policy(), &self.member_id()?, &added);
        let mut unreleased: Vec<_> = output.outbound[first_effect..]
            .iter()
            .map(|item| item.inner.item_id.clone())
            .collect();
        if let Some(pending) = pending.filter(|_| canonical_is_local) {
            unreleased.extend(keep_group_welcome(
                candidate,
                &stored.group_id,
                prior.relay_url(),
                pending.welcome,
                &pending.welcome_destinations,
                &requesters,
                &format!("{command_id}:welcome"),
            )?);
        }
        hold_pending_invitees(candidate, &stored.group_id, unreleased);
        Ok(())
    }

    pub(in crate::client::transaction) fn stage_change_group_policy(
        &self,
        command_id: &str,
        change: &proto::ChangeGroupPolicy,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let kind = proto::GroupPolicyChangeKind::try_from(change.kind)
            .map_err(|_| Error::MalformedBundle)?;
        if kind == proto::GroupPolicyChangeKind::MemberAdded {
            return self.stage_invite_group_member(command_id, change, candidate, output);
        }
        if kind == proto::GroupPolicyChangeKind::MemberLeft {
            return self.stage_propose_group_leave(command_id, change, candidate, output);
        }
        if kind == proto::GroupPolicyChangeKind::MemberRemoved
            && cancel_invitations(candidate, Some(&change.group_id), &change.subject_identity)
            && !PigeonGroupPolicy::decode(&find_stored_group(candidate, &change.group_id)?.policy)?
                .members()
                .iter()
                .any(|member| member.as_slice() == change.subject_identity)
        {
            return Ok(());
        }
        if candidate
            .pending_group_mutations
            .iter()
            .any(|pending| pending.group_id == change.group_id)
        {
            return Err(Error::GroupBusy("group mutation"));
        }
        let stored = find_open_group(candidate, &change.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let actor = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let action = action_from_change(change, actor)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let pending = engine.stage_candidate(&self.identity, &mut mls_storage, action)?;
        save_mls(candidate, &mls_storage)?;
        let coordinator_candidate =
            GroupMutationCandidate::new(Vec::new(), pending.commit().to_vec())?.encode();
        candidate
            .pending_group_mutations
            .push(pending_group_mutation(
                change.group_id.clone(),
                stored.epoch,
                &pending,
                Vec::new(),
                Vec::new(),
                coordinator_candidate.clone(),
            ));
        output.outbound.push(coordinator_submission(
            command_id,
            &stored,
            engine.policy().coordination_id(),
            coordinator_candidate,
        ));
        Ok(())
    }
}

/// Drops what is still pending for a change that lost its epoch: its commit,
/// and the registration of the relay mailbox it would have moved the group to.
pub(in crate::client::transaction) fn drop_submission(
    candidate: &mut proto::ClientCheckpoint,
    lost: &proto::PendingGroupMutation,
) -> Result<(), Error> {
    let moves = is_recovery(lost)? || !lost.registration_item_id.is_empty();
    let coordination_id = PigeonGroupPolicy::decode(&lost.next_policy)?.coordination_id();
    candidate.pending_outbound.retain(|item| {
        let is_commit = item.kind == proto::OutboundKind::GroupCoordinator as i32
            && proto::GroupCoordinatorSubmission::decode(item.payload.as_slice())
                .is_ok_and(|submission| submission.candidate == lost.coordinator_candidate);
        let is_registration = moves
            && item.kind == proto::OutboundKind::GroupRelayRegistration as i32
            && item.destination == coordination_id;
        !is_commit && !is_registration
    });
    Ok(())
}

pub(in crate::client::transaction) fn is_recovery(
    pending: &proto::PendingGroupMutation,
) -> Result<bool, Error> {
    Ok(
        GroupMutationCandidate::decode(&pending.coordinator_candidate)?
            .recovery_certificate()
            .is_some(),
    )
}

/// The proposals already in this member's MLS proposal store for the group:
/// those its own staged commit carried, and its own pending self-remove.
fn held_proposals(
    candidate: &proto::ClientCheckpoint,
    pending: Option<&proto::PendingGroupMutation>,
    group_id: &[u8],
) -> Result<Vec<Vec<u8>>, Error> {
    let mut held = match pending {
        Some(pending) => GroupMutationCandidate::decode(&pending.coordinator_candidate)?
            .proposals()
            .to_vec(),
        None => Vec::new(),
    };
    let leaves = candidate.pending_group_leaves.iter();
    held.extend(
        leaves
            .filter(|leave| leave.group_id == group_id && !leave.proposal.is_empty())
            .map(|leave| leave.proposal.clone()),
    );
    Ok(held)
}
