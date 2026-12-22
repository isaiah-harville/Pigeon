use prost::Message;

use super::PigeonClient;
use super::group_invitation::settle_in_flight_invitees;
use super::group_policy::{drop_submission, is_recovery};
use crate::Error;
use crate::client::{ClientOutput, OutboundItem};
use crate::group::{
    CoordinatorBinding, CoordinatorChain, GroupApplication, GroupEngine, GroupId,
    GroupMutationCandidate, GroupRelayRegistration, PigeonGroupPolicy, RecoveryCertificate,
    RecoveryControlKind, RecoveryEndorsement, RecoveryError, RecoveryProposal,
};
use crate::identity::{IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::{StateStore, TransactionalOpenMlsStorage};
use crate::wire::{PROTOCOL_VERSION, proto};

struct RecoveryControl {
    group_id: GroupId,
    kind: RecoveryControlKind,
    recipient: Option<SigningPublicKey>,
    payload: Vec<u8>,
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn stage_begin_group_recovery(
        &self,
        command_id: &str,
        recovery: &proto::BeginGroupRecovery,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let group_id = GroupId::from_bytes(
            recovery
                .group_id
                .as_slice()
                .try_into()
                .map_err(|_| Error::InvalidKey)?,
        );
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == group_id.as_bytes())
            .cloned()
            .ok_or(Error::InvalidKey)?;
        if let Some(index) = pending_mutation_index(candidate, &stored.group_id)
            && is_recovery(&candidate.pending_group_mutations[index])?
        {
            return Err(Error::GroupBusy("group recovery"));
        }
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if !policy.is_admin(local_identity) {
            return Err(Error::InvalidSignature);
        }
        let chain = CoordinatorChain::decode(
            &stored.coordinator_chain,
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        // One recovery per group. A pending proposal that no longer matches the
        // group's epoch, policy, or receipt head can never reach quorum, so a
        // fresh proposal replaces it instead of blocking recovery forever.
        if let Some(index) = pending_recovery_index(candidate, group_id)? {
            let pending =
                RecoveryProposal::decode(&candidate.pending_group_recoveries[index].proposal)
                    .map_err(|_| Error::InvalidSignature)?;
            if pending
                .verify(&policy, stored.epoch, chain.receipt_head())
                .is_ok()
            {
                return Err(Error::GroupBusy("group recovery"));
            }
            candidate.pending_group_recoveries.remove(index);
        }
        let proposal = RecoveryProposal::new(
            &policy,
            stored.epoch,
            chain.receipt_head(),
            recovery.replacement_relay_url.clone(),
            CoordinatorBinding::new(
                recovery
                    .replacement_coordination_id
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::InvalidKey)?,
                recovery
                    .replacement_coordinator_public_key
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::InvalidKey)?,
            ),
        )
        .map_err(|_| Error::InvalidKey)?;
        let mut endorsements = Vec::new();
        if policy.can_endorse_recovery(local_identity) {
            endorsements.push(RecoveryEndorsement::sign(&proposal, &self.identity)?.encode());
        }
        candidate
            .pending_group_recoveries
            .push(proto::PendingGroupRecovery {
                proposal: proposal.encode(),
                endorsements,
            });

        if policy
            .admins()
            .iter()
            .copied()
            .any(|admin| admin != local_identity && policy.can_endorse_recovery(admin))
        {
            self.stage_recovery_control(
                command_id,
                RecoveryControl {
                    group_id,
                    kind: RecoveryControlKind::Proposal,
                    recipient: None,
                    payload: proposal.encode(),
                },
                candidate,
                output,
            )?;
        }
        self.try_finalize_group_recovery(command_id, group_id, candidate, output)
    }

    /// Endorses a recovery proposal received inside `group_id`. Proposals that
    /// do not match this device's view of the group are consumed without an
    /// endorsement: a stale or forged proposal must neither be signed nor
    /// block the group's ordered message stream.
    pub(super) fn stage_apply_group_recovery_proposal(
        &self,
        command_id: &str,
        group_id: GroupId,
        sender: SigningPublicKey,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Ok(proposal) = RecoveryProposal::decode(&inbound.payload) else {
            return Ok(());
        };
        if proposal.group_id() != *group_id.as_bytes() {
            return Ok(());
        }
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == group_id.as_bytes())
            .cloned()
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if !policy.is_admin(sender) || !policy.can_endorse_recovery(local_identity) {
            return Ok(());
        }
        let chain = CoordinatorChain::decode(
            &stored.coordinator_chain,
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        if proposal
            .verify(&policy, stored.epoch, chain.receipt_head())
            .is_err()
        {
            return Ok(());
        }
        let endorsement = RecoveryEndorsement::sign(&proposal, &self.identity)?;
        self.stage_recovery_control(
            command_id,
            RecoveryControl {
                group_id,
                kind: RecoveryControlKind::Endorsement,
                recipient: Some(sender),
                payload: endorsement.encode(),
            },
            candidate,
            output,
        )?;
        Ok(())
    }

    /// Records an endorsement for this group's pending recovery. Endorsements
    /// that arrive after the recovery finalized, duplicate a signer, or do not
    /// verify against the pending proposal are consumed and ignored.
    pub(super) fn stage_apply_group_recovery_endorsement(
        &self,
        command_id: &str,
        group_id: GroupId,
        sender: SigningPublicKey,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Ok(endorsement) = RecoveryEndorsement::decode(&inbound.payload) else {
            return Ok(());
        };
        if endorsement.signer_identity() != sender {
            return Ok(());
        }
        let Some(index) = pending_recovery_index(candidate, group_id)? else {
            return Ok(());
        };
        let pending = &candidate.pending_group_recoveries[index];
        if pending.endorsements.iter().any(|encoded| {
            RecoveryEndorsement::decode(encoded)
                .is_ok_and(|existing| existing.signer_identity() == sender)
        }) {
            return Ok(());
        }
        let proposal =
            RecoveryProposal::decode(&pending.proposal).map_err(|_| Error::InvalidSignature)?;
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == group_id.as_bytes())
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        if endorsement.verify(&proposal, &policy).is_err() {
            return Ok(());
        }
        candidate.pending_group_recoveries[index]
            .endorsements
            .push(endorsement.encode());
        self.try_finalize_group_recovery(command_id, group_id, candidate, output)
    }

    fn try_finalize_group_recovery(
        &self,
        command_id: &str,
        group_id: GroupId,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(index) = pending_recovery_index(candidate, group_id)? else {
            return Ok(());
        };
        let pending = candidate.pending_group_recoveries[index].clone();
        let proposal =
            RecoveryProposal::decode(&pending.proposal).map_err(|_| Error::InvalidSignature)?;
        let endorsements = pending
            .endorsements
            .iter()
            .map(|encoded| RecoveryEndorsement::decode(encoded))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::InvalidSignature)?;
        if endorsements.is_empty() {
            return Ok(());
        }
        let certificate = RecoveryCertificate::new(proposal.clone(), endorsements)
            .map_err(|_| Error::InvalidSignature)?;
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == proposal.group_id().as_slice())
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let chain = CoordinatorChain::decode(
            &stored.coordinator_chain,
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        match certificate.verify(&policy, stored.epoch, chain.receipt_head()) {
            Ok(()) => {}
            Err(RecoveryError::InsufficientQuorum) => return Ok(()),
            Err(_) => return Err(Error::InvalidSignature),
        }
        candidate.pending_group_recoveries.remove(index);
        self.stage_recover_group(
            command_id,
            &proto::RecoverGroup {
                recovery_certificate: certificate.encode(),
            },
            candidate,
            output,
        )
    }

    pub(super) fn stage_recover_group(
        &self,
        command_id: &str,
        recovery: &proto::RecoverGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let certificate = RecoveryCertificate::decode(&recovery.recovery_certificate)
            .map_err(|_| Error::InvalidSignature)?;
        let group_index = candidate
            .groups
            .iter()
            .position(|stored| {
                stored.group_id.as_slice() == certificate.proposal().group_id().as_slice()
            })
            .ok_or(Error::InvalidKey)?;
        let stored = candidate.groups[group_index].clone();
        let replaced = pending_mutation_index(candidate, &stored.group_id);
        if let Some(index) = replaced
            && is_recovery(&candidate.pending_group_mutations[index])?
        {
            return Err(Error::GroupBusy("group recovery"));
        }
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if !policy.is_admin(local_identity) {
            return Err(Error::InvalidSignature);
        }
        let chain = CoordinatorChain::decode(
            &stored.coordinator_chain,
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        certificate
            .verify(&policy, stored.epoch, chain.receipt_head())
            .map_err(|_| Error::InvalidSignature)?;

        let mut mls_storage =
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        // The old coordinator has not ordered this admin's own change, and the
        // recovery takes its epoch.
        if let Some(index) = replaced {
            engine.discard_pending_commit(&mls_storage)?;
            engine.discard_proposals(&mls_storage)?;
            let lost = candidate.pending_group_mutations.remove(index);
            drop_submission(candidate, &lost)?;
            settle_in_flight_invitees(candidate, &stored.group_id, false);
        }
        let pending = engine.stage_recovery(
            &self.identity,
            &mut mls_storage,
            &certificate,
            chain.receipt_head(),
        )?;
        let mutation =
            GroupMutationCandidate::with_recovery(pending.commit().to_vec(), certificate.encode())?;
        let next_epoch = stored.epoch.checked_add(1).ok_or(Error::Serialization)?;
        let registration =
            GroupRelayRegistration::create(&self.identity, pending.next_policy(), next_epoch)?;

        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        candidate
            .pending_group_mutations
            .push(proto::PendingGroupMutation {
                group_id: stored.group_id,
                base_epoch: stored.epoch,
                commit: pending.commit().to_vec(),
                next_policy: pending.next_policy().encode(),
                event_kind: proto::GroupPolicyChangeKind::RelayChanged as i32,
                actor_identity: pending.event().actor.to_vec(),
                subject_identities: Vec::new(),
                welcome: Vec::new(),
                welcome_destinations: Vec::new(),
                coordinator_candidate: mutation.encode(),
            });
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:register-replacement"),
                kind: proto::OutboundKind::GroupRelayRegistration as i32,
                relay_url: pending.next_policy().relay_url().to_owned(),
                destination: pending.next_policy().coordination_id().to_vec(),
                payload: registration.encode(),
                local_only: false,
                ..Default::default()
            },
        });
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:coordinate-recovery"),
                kind: proto::OutboundKind::GroupCoordinator as i32,
                relay_url: pending.next_policy().relay_url().to_owned(),
                destination: pending.next_policy().coordination_id().to_vec(),
                payload: proto::GroupCoordinatorSubmission {
                    version: PROTOCOL_VERSION,
                    claimed_base_epoch: stored.epoch,
                    candidate: mutation.encode(),
                }
                .encode_to_vec(),
                local_only: false,
                ..Default::default()
            },
        });
        Ok(())
    }

    fn stage_recovery_control(
        &self,
        command_id: &str,
        control: RecoveryControl,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == control.group_id.as_bytes())
            .cloned()
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut mls_storage =
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let ciphertext = engine.encrypt_application(
            &self.identity,
            &mut mls_storage,
            GroupApplication::recovery_control(control.kind, control.recipient, control.payload),
        )?;
        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:recovery-control"),
                kind: proto::OutboundKind::GroupMessage as i32,
                relay_url: stored.relay_url,
                destination: engine.policy().coordination_id().to_vec(),
                payload: ciphertext.encode(),
                local_only: false,
                ..Default::default()
            },
        });
        Ok(())
    }
}

fn pending_mutation_index(candidate: &proto::ClientCheckpoint, group_id: &[u8]) -> Option<usize> {
    candidate
        .pending_group_mutations
        .iter()
        .position(|pending| pending.group_id == group_id)
}

fn pending_recovery_index(
    candidate: &proto::ClientCheckpoint,
    group_id: GroupId,
) -> Result<Option<usize>, Error> {
    for (index, pending) in candidate.pending_group_recoveries.iter().enumerate() {
        let proposal =
            RecoveryProposal::decode(&pending.proposal).map_err(|_| Error::InvalidSignature)?;
        if proposal.group_id() == *group_id.as_bytes() {
            return Ok(Some(index));
        }
    }
    Ok(None)
}
