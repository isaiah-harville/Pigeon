use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use openmls_traits::storage::StorageProvider as _;
use tls_codec::{Deserialize, Serialize};

use super::GroupEngine;
use super::removal::{
    departing_member, queue_self_remove, restore_own_leave, take_own_leave,
    validate_membership_proposals,
};
use super::roster::{
    credential_member, insert_leaf, leaf_bindings, policy_extensions, policy_from_context,
    require_own_leaf, verify_group_policy,
};
use crate::Error;
use crate::group::message::GROUP_MESSAGE_ID_BYTES;
use crate::group::{
    ChangeEvidence, GroupAction, GroupCiphertext, GroupId, GroupMessageId, GroupMutationCandidate,
    PendingMutation, PigeonGroupPolicy, PolicyEvent, RecoveryCertificate,
};
use crate::identity::{PlatformMlsSigner, SecureIdentity};
use crate::pairwise::sender_ratchet;
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{MAX_MLS_OBJECT_BYTES, MAX_PAST_EPOCHS};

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
        let signer = PlatformMlsSigner::new(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let own_leave = take_own_leave(&mut group, provider)?;
        let bundle = group
            .commit_builder()
            .propose_group_context_extensions(policy_extensions(&candidate)?)
            .map_err(|_| Error::Mls("propose recovery policy extension"))?
            .load_psks(provider.storage())
            .map_err(|_| Error::Mls("load pre-shared keys"))?
            .build(provider.rand(), provider.crypto(), &signer, |_| true)
            .map_err(|_| signer.refused("build recovery commit"))?
            .stage_commit(provider)
            .map_err(|_| Error::Mls("stage recovery commit"))?;
        restore_own_leave(&mut group, provider, own_leave)?;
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
        let signer = PlatformMlsSigner::new(identity);
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        require_own_leaf(&group, actor)?;
        let own_index = group.own_leaf_index();
        let (proposal, _) = group
            .propose_remove_member(provider, &signer, own_index)
            .map_err(|_| signer.refused("create self-remove proposal"))?;
        proposal
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)
    }

    /// Gives up this member's staged commit, so the epoch can take another. The
    /// proposals it carried stay in the MLS proposal store.
    pub(crate) fn discard_pending_commit(
        &mut self,
        storage: &TransactionalOpenMlsStorage,
    ) -> Result<(), Error> {
        let provider = storage.provider();
        load_group(provider, self.group_id)?
            .clear_pending_commit(provider.storage())
            .map_err(|_| Error::Mls("discard staged commit"))
    }

    /// Deletes the group's MLS state once this client is out of it. It can read
    /// nothing later, and its relay capability is revoked.
    pub(crate) fn delete(&self, storage: &TransactionalOpenMlsStorage) -> Result<(), Error> {
        let provider = storage.provider();
        delete_group(provider, load_group(provider, self.group_id)?)
    }

    /// Empties the MLS proposal store, whose proposals every commit includes, but
    /// for this member's own leave.
    pub(crate) fn discard_proposals(
        &mut self,
        storage: &TransactionalOpenMlsStorage,
    ) -> Result<(), Error> {
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let own_leave = take_own_leave(&mut group, provider)?;
        group
            .clear_pending_proposals(provider.storage())
            .map_err(|_| Error::Mls("discard proposals"))?;
        restore_own_leave(&mut group, provider, own_leave)
    }

    /// The member's self-remove proposal wrapped as a group relay entry, so
    /// it reaches every admin through the group itself.
    pub(crate) fn leave_entry<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<GroupCiphertext, Error> {
        let proposal = self.propose_leave(identity, storage)?;
        let mut message_id = [0_u8; GROUP_MESSAGE_ID_BYTES];
        getrandom::getrandom(&mut message_id).map_err(|_| Error::Entropy)?;
        Ok(GroupCiphertext::new(
            self.group_id,
            self.epoch,
            GroupMessageId::from_bytes(message_id),
            proposal,
        ))
    }

    /// Stages the commit for a member's self-remove proposal. In a version 5
    /// group the member's other devices go with it.
    pub fn stage_leave_candidate<I: SecureIdentity>(
        &mut self,
        identity: &I,
        storage: &mut TransactionalOpenMlsStorage,
        proposal: &[u8],
    ) -> Result<PendingMutation, Error> {
        if self.pending.is_some() {
            return Err(Error::Mls("candidate already pending"));
        }
        if proposal.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("MLS proposal bytes"));
        }
        let committer = identity.ensure_public_key(crate::IdentityPurpose::Root)?;
        let provider = storage.provider();
        let mut group = load_group(provider, self.group_id)?;
        let own = Sender::Member(group.own_leaf_index());
        if group
            .pending_proposals()
            .any(|queued| *queued.sender() != own)
        {
            return Err(Error::Mls("unrelated proposal already pending"));
        }
        let actor = queue_self_remove(&mut group, provider, proposal, &self.policy)?;
        let action = GroupAction::Leave { actor, committer };
        self.stage_commit(identity, storage, action, Vec::new(), Some(actor), None)
    }

    pub fn merge_canonical(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        commit: &[u8],
    ) -> Result<PolicyEvent, Error> {
        let candidate = GroupMutationCandidate::new(Vec::new(), commit.to_vec())?;
        self.merge_canonical_candidate(storage, &candidate, &[])
    }

    /// Merges the coordinator's canonical candidate. `held_proposals` are
    /// the proposals already in this member's MLS proposal store: its own
    /// pending self-remove, or the one its losing commit queued. A member
    /// cannot process those messages a second time, so a candidate carrying
    /// only them is merged against the store as it is.
    pub fn merge_canonical_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        held_proposals: &[Vec<u8>],
    ) -> Result<PolicyEvent, Error> {
        self.merge_canonical_with(
            storage,
            candidate,
            &ChangeEvidence::default(),
            held_proposals,
        )
    }

    /// Like [`Self::merge_canonical_candidate`], for a version 5 or 6 group.
    ///
    /// `evidence` is what the candidate carries. When everything else holds but
    /// this client cannot check one of its lists, nothing is merged and the
    /// error is [`DirectoryError::Untrusted`].
    pub(crate) fn merge_canonical_with(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        evidence: &ChangeEvidence,
        held_proposals: &[Vec<u8>],
    ) -> Result<PolicyEvent, Error> {
        self.merge_candidate(storage, candidate, None, evidence, held_proposals)
    }

    pub fn merge_recovery_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        certificate: &RecoveryCertificate,
        receipt_head: [u8; 32],
        held_proposals: &[Vec<u8>],
    ) -> Result<PolicyEvent, Error> {
        self.merge_candidate(
            storage,
            candidate,
            Some((certificate, receipt_head)),
            &ChangeEvidence::default(),
            held_proposals,
        )
    }

    fn merge_candidate(
        &mut self,
        storage: &mut TransactionalOpenMlsStorage,
        candidate: &GroupMutationCandidate,
        recovery: Option<(&RecoveryCertificate, [u8; 32])>,
        evidence: &ChangeEvidence,
        held_proposals: &[Vec<u8>],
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
        }

        let is_held = |proposal| held_proposals.contains(proposal);
        if candidate.proposals().is_empty() || !candidate.proposals().iter().all(is_held) {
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
        } else if let Some(departing) = departing_member(&group, &self.policy, &staged, actor)? {
            let action = GroupAction::Leave {
                actor: departing,
                committer: actor,
            };
            self.policy.authenticate_action(&candidate, &action)?
        } else if let Some(rejection) = &evidence.rejection {
            let (rejected_by, device) = rejection.verify(&self.policy)?;
            let action = GroupAction::RejectDevice {
                actor: rejected_by,
                committer: actor,
                device: Box::new(device),
            };
            self.policy.authenticate_action(&candidate, &action)?
        } else {
            self.policy
                .authenticate_candidate(&candidate, actor, &evidence.devices)?
        };
        validate_membership_proposals(&group, &self.policy, &candidate, &staged)?;
        if let Some(persons) = self.policy.persons() {
            for evidence in &evidence.devices {
                persons.check_trust(evidence)?;
            }
        }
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

/// Whether a group relay entry carries an MLS proposal rather than an
/// application message. The content type is in the clear MLS header.
pub(crate) fn carries_proposal(ciphertext: &GroupCiphertext) -> bool {
    MlsMessageIn::tls_deserialize_exact(ciphertext.ciphertext())
        .ok()
        .and_then(|message| message.try_into_protocol_message().ok())
        .is_some_and(|message| message.content_type() == ContentType::Proposal)
}

pub(super) fn load_group(
    provider: &impl OpenMlsProvider,
    group_id: GroupId,
) -> Result<MlsGroup, Error> {
    let mut group = MlsGroup::load(
        provider.storage(),
        &openmls::prelude::GroupId::from_slice(group_id.as_bytes()),
    )
    .map_err(|_| Error::Serialization)?
    .ok_or(Error::Serialization)?;
    let config = group_config();
    if *group.configuration() != config {
        group
            .set_configuration(provider.storage(), &config)
            .map_err(|_| Error::Serialization)?;
    }
    Ok(group)
}

/// Deletes a group's state and this client's current private keys in it.
pub(super) fn delete_group(
    provider: &impl OpenMlsProvider,
    mut group: MlsGroup,
) -> Result<(), Error> {
    let storage = provider.storage();
    if let Some(leaf) = group.own_leaf_node() {
        storage
            .delete_encryption_key_pair(leaf.encryption_key())
            .map_err(|_| Error::Mls("delete group leaf key"))?;
    }
    group
        .delete(storage)
        .map_err(|_| Error::Mls("delete group"))
}

/// How this client runs every group, whoever created it. Loading a group
/// applies it, so a group stored under another configuration is corrected. A
/// Welcome must carry the ratchet tree, or the member it adds cannot join.
pub(super) fn group_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
        .use_ratchet_tree_extension(true)
        .max_past_epochs(MAX_PAST_EPOCHS)
        .sender_ratchet_configuration(sender_ratchet())
        .build()
}
