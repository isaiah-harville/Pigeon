use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use tls_codec::{Deserialize, Serialize};

use super::GroupEngine;
use super::roster::{
    credential_member, indexed_member, insert_leaf, leaf_bindings, policy_extensions,
    policy_from_context, require_own_leaf, verify_group_policy,
};
use crate::Error;
use crate::group::{
    GroupAction, GroupId, GroupMutationCandidate, PendingMutation, PigeonGroupPolicy, PolicyEvent,
    RecoveryCertificate,
};
use crate::identity::{MemberId, PlatformMlsSigner, SecureIdentity, SigningPublicKey};
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::MAX_MLS_OBJECT_BYTES;

impl GroupEngine {
    pub fn stage_recovery<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        certificate: &RecoveryCertificate,
        receipt_head: [u8; 32],
    ) -> Result<PendingMutation, Error> {
        if self.pending.is_some() {
            return Err(Error::Mls("candidate already pending"));
        }
        certificate
            .verify(&self.policy, self.epoch, receipt_head)
            .map_err(|_| Error::InvalidSignature)?;
        let actor = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let (candidate, event) = self.policy.recovered_policy(actor, certificate)?;
        let signer = PlatformMlsSigner(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let bundle = group
            .commit_builder()
            .propose_group_context_extensions(policy_extensions(&candidate)?)
            .map_err(|_| Error::Mls("propose recovery policy extension"))?
            .load_psks(provider.storage())
            .map_err(|_| Error::Mls("load pre-shared keys"))?
            .build(provider.rand(), provider.crypto(), &signer, |_| true)
            .map_err(|_| Error::Mls("build recovery commit"))?
            .stage_commit(provider)
            .map_err(|_| Error::Mls("stage recovery commit"))?;
        let pending = PendingMutation {
            commit: bundle
                .commit()
                .tls_serialize_detached()
                .map_err(|_| Error::Serialization)?,
            policy: candidate,
            event,
            welcome: None,
        };
        self.pending = Some(pending.clone());
        Ok(pending)
    }

    pub fn propose_leave<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Vec<u8>, Error> {
        let actor = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        self.policy.can_leave(actor)?;
        let signer = PlatformMlsSigner(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        require_own_leaf(&group, actor)?;
        let own_index = group.own_leaf_index();
        let (proposal, _) = group
            .propose_remove_member(provider, &signer, own_index)
            .map_err(|_| Error::Mls("create self-remove proposal"))?;
        proposal
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)
    }

    pub fn stage_leave_candidate<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        departing: SigningPublicKey,
        proposal: &[u8],
    ) -> Result<PendingMutation, Error> {
        if self.pending.is_some() {
            return Err(Error::Mls("candidate already pending"));
        }
        if proposal.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("MLS proposal bytes"));
        }
        let committer = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let action = GroupAction::Leave {
            actor: departing,
            committer,
        };
        let signer = PlatformMlsSigner(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        if group.has_pending_proposals() {
            return Err(Error::Mls("unrelated proposal already pending"));
        }
        if queue_self_remove(&mut group, provider, proposal, &self.policy)? != departing {
            return Err(Error::InvalidSignature);
        }
        let (candidate, event) = self.policy.apply(&action)?;
        let bundle = group
            .commit_builder()
            .propose_group_context_extensions(policy_extensions(&candidate)?)
            .map_err(|_| Error::Mls("propose leave policy extension"))?
            .load_psks(provider.storage())
            .map_err(|_| Error::Mls("load pre-shared keys"))?
            .build(provider.rand(), provider.crypto(), &signer, |_| true)
            .map_err(|_| Error::Mls("build leave commit"))?
            .stage_commit(provider)
            .map_err(|_| Error::Mls("stage leave commit"))?;
        let pending = PendingMutation {
            commit: bundle
                .commit()
                .tls_serialize_detached()
                .map_err(|_| Error::Serialization)?,
            policy: candidate,
            event,
            welcome: None,
        };
        self.pending = Some(pending.clone());
        Ok(pending)
    }

    pub fn merge_canonical(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        commit: &[u8],
    ) -> Result<PolicyEvent, Error> {
        let candidate = GroupMutationCandidate::new(Vec::new(), commit.to_vec())?;
        self.merge_canonical_candidate(storage, &candidate)
    }

    pub fn merge_canonical_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
    ) -> Result<PolicyEvent, Error> {
        self.merge_candidate(storage, candidate, None)
    }

    pub fn merge_recovery_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        certificate: &RecoveryCertificate,
        receipt_head: [u8; 32],
    ) -> Result<PolicyEvent, Error> {
        self.merge_candidate(storage, candidate, Some((certificate, receipt_head)))
    }

    fn merge_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        recovery: Option<(&RecoveryCertificate, [u8; 32])>,
    ) -> Result<PolicyEvent, Error> {
        match (candidate.recovery_certificate(), recovery) {
            (Some(encoded), Some((certificate, receipt_head)))
                if encoded == certificate.encode().as_slice() =>
            {
                certificate
                    .verify(&self.policy, self.epoch, receipt_head)
                    .map_err(|_| Error::InvalidSignature)?;
            }
            (None, None) => {}
            _ => return Err(Error::InvalidSignature),
        }
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let mut discarded_local_commit = false;
        if let Some(pending) = self.pending.take() {
            if pending.commit == candidate.commit() {
                group
                    .merge_pending_commit(provider)
                    .map_err(|_| Error::Mls("merge local canonical commit"))?;
                verify_group_policy(&group, &pending.policy)?;
                self.policy = pending.policy;
                self.epoch = group.epoch().as_u64();
                return Ok(pending.event);
            }
            group
                .clear_pending_commit(provider.storage())
                .map_err(|_| Error::Mls("discard non-canonical local commit"))?;
            discarded_local_commit = true;
        }

        if discarded_local_commit || !group.has_pending_proposals() {
            group
                .clear_pending_proposals(provider.storage())
                .map_err(|_| Error::Mls("clear non-canonical proposals"))?;
            for proposal in candidate.proposals() {
                queue_self_remove(&mut group, provider, proposal, &self.policy)?;
            }
        }

        let message = MlsMessageIn::tls_deserialize_exact(candidate.commit())
            .map_err(|_| Error::Serialization)?;
        let protocol_message = message
            .try_into_protocol_message()
            .map_err(|_| Error::Serialization)?;
        let processed = group
            .process_message(provider, protocol_message)
            .map_err(|_| Error::Mls("authenticate canonical commit"))?;
        let actor = credential_member(&self.policy, processed.credential())?;
        let ProcessedMessageContent::StagedCommitMessage(staged) = processed.into_content() else {
            return Err(Error::Mls("canonical message was not a commit"));
        };
        let mut bindings = leaf_bindings(&group)?;
        for add in staged.add_proposals() {
            insert_leaf(&mut bindings, add.add_proposal().key_package().leaf_node())?;
        }
        let candidate = policy_from_context(staged.group_context().extensions(), &bindings)?;
        let event = if let Some((certificate, _)) = recovery {
            self.policy.recover(&candidate, actor, certificate)?
        } else if let Some(departing) =
            authenticated_self_remove(&group, &self.policy, &staged, actor)?
        {
            self.policy.authenticate_action(
                &candidate,
                &GroupAction::Leave {
                    actor: departing,
                    committer: actor,
                },
            )?
        } else {
            self.policy.authenticate_candidate(&candidate, actor)?
        };
        validate_membership_proposals(&group, &self.policy, &staged, &event)?;
        group
            .merge_staged_commit(provider, *staged)
            .map_err(|_| Error::Mls("merge remote canonical commit"))?;
        verify_group_policy(&group, &candidate)?;
        self.policy = candidate;
        self.epoch = group.epoch().as_u64();
        Ok(event)
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn policy(&self) -> &PigeonGroupPolicy {
        &self.policy
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}

fn authenticated_self_remove(
    group: &MlsGroup,
    policy: &PigeonGroupPolicy,
    staged: &StagedCommit,
    committer: SigningPublicKey,
) -> Result<Option<SigningPublicKey>, Error> {
    let mut removals = staged.remove_proposals();
    let Some(removal) = removals.next() else {
        return Ok(None);
    };
    if removals.next().is_some() {
        return Err(Error::InvalidSignature);
    }
    let removed = indexed_member(group, policy, removal.remove_proposal().removed())?;
    let Sender::Member(sender_index) = removal.sender() else {
        return Ok(None);
    };
    let proposer = indexed_member(group, policy, *sender_index)?;
    Ok((proposer == removed && proposer != committer).then_some(removed))
}

fn validate_membership_proposals(
    group: &MlsGroup,
    policy: &PigeonGroupPolicy,
    staged: &StagedCommit,
    event: &PolicyEvent,
) -> Result<(), Error> {
    let adds: Vec<_> = staged.add_proposals().collect();
    let removals: Vec<_> = staged.remove_proposals().collect();
    match event.kind {
        crate::group::PolicyEventKind::MemberAdded => {
            let mut added = adds
                .iter()
                .map(|add| {
                    MemberId::from_credential(
                        add.add_proposal().key_package().leaf_node().credential(),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            added.sort_unstable();
            let mut expected: Vec<_> = event.subjects.iter().map(MemberId::of).collect();
            expected.sort_unstable();
            if !removals.is_empty() || added != expected {
                return Err(Error::InvalidSignature);
            }
        }
        crate::group::PolicyEventKind::MemberRemoved
        | crate::group::PolicyEventKind::MemberLeft => {
            let [subject] = event.subjects.as_slice() else {
                return Err(Error::InvalidSignature);
            };
            if !adds.is_empty()
                || removals.len() != 1
                || indexed_member(group, policy, removals[0].remove_proposal().removed())?
                    != *subject
            {
                return Err(Error::InvalidSignature);
            }
        }
        _ if !adds.is_empty() || !removals.is_empty() => return Err(Error::InvalidSignature),
        _ => {}
    }
    Ok(())
}

fn queue_self_remove(
    group: &mut MlsGroup,
    provider: &impl OpenMlsProvider,
    proposal: &[u8],
    policy: &PigeonGroupPolicy,
) -> Result<SigningPublicKey, Error> {
    let message =
        MlsMessageIn::tls_deserialize_exact(proposal).map_err(|_| Error::Serialization)?;
    let protocol_message = message
        .try_into_protocol_message()
        .map_err(|_| Error::Serialization)?;
    let processed = group
        .process_message(provider, protocol_message)
        .map_err(|_| Error::Mls("authenticate self-remove proposal"))?;
    let proposer = credential_member(policy, processed.credential())?;
    let ProcessedMessageContent::ProposalMessage(queued) = processed.into_content() else {
        return Err(Error::Mls("leave input was not a proposal"));
    };
    let Proposal::Remove(remove) = queued.proposal() else {
        return Err(Error::Mls("leave input was not a remove proposal"));
    };
    if remove.removed() != super::roster::member_index(group, proposer)?
        || !matches!(queued.sender(), Sender::Member(index) if *index == remove.removed())
    {
        return Err(Error::InvalidSignature);
    }
    group
        .store_pending_proposal(provider.storage(), *queued)
        .map_err(|_| Error::Mls("store self-remove proposal"))?;
    Ok(proposer)
}

pub(super) fn load_group(
    provider: &impl OpenMlsProvider,
    group_id: GroupId,
) -> Result<MlsGroup, Error> {
    MlsGroup::load(
        provider.storage(),
        &openmls::prelude::GroupId::from_slice(group_id.as_bytes()),
    )
    .map_err(|_| Error::Mls("load group"))?
    .ok_or(Error::Mls("group not found"))
}

pub(super) fn action_actor(action: &GroupAction) -> SigningPublicKey {
    match action {
        GroupAction::Add { actor, .. }
        | GroupAction::Remove { actor, .. }
        | GroupAction::Leave { actor, .. }
        | GroupAction::Promote { actor, .. }
        | GroupAction::Demote { actor, .. }
        | GroupAction::Rename { actor, .. }
        | GroupAction::SetMesh { actor, .. }
        | GroupAction::SetRelay { actor, .. }
        | GroupAction::Dissolve { actor } => *actor,
    }
}
