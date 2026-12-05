// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A member leaves through the group itself. The signed MLS self-remove
//! proposal is a group relay entry, so every admin reads it with the rest of
//! the group's traffic and any online admin commits it. The leaver needs no
//! 1:1 chat with an admin.

use super::membership::{coordinator_submission, pending_group_mutation};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::find_stored_group;
use crate::client::{ClientOutput, OutboundItem};
use crate::group::{GroupCiphertext, GroupEngine, GroupMutationCandidate, PigeonGroupPolicy};
use crate::identity::{IdentityPurpose, SecureIdentity};
use crate::storage::{StateStore, TransactionalOpenMlsStorage};
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn stage_propose_group_leave(
        &self,
        command_id: &str,
        change: &proto::ChangeGroupPolicy,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if candidate
            .pending_group_leaves
            .iter()
            .any(|pending| pending.group_id == change.group_id)
        {
            return Err(Error::Mls("group leave already pending"));
        }
        if candidate
            .pending_group_mutations
            .iter()
            .any(|pending| pending.group_id == change.group_id)
        {
            return Err(Error::Mls("group mutation already pending"));
        }
        let stored = find_stored_group(candidate, &change.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut mls_storage =
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let (item, proposal) = self.leave_entry(
            &format!("{command_id}:leave"),
            &mut engine,
            &mut mls_storage,
        )?;
        output.outbound.push(item);
        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        candidate
            .pending_group_leaves
            .push(proto::PendingGroupLeave {
                group_id: change.group_id.clone(),
                proposal,
            });
        Ok(())
    }

    /// Settles this member's pending leave after a canonical commit merged.
    /// A commit that removed this member, or dissolved the group, ends it. A
    /// proposal is bound to its epoch and the merge dropped it, so a leave
    /// still pending is proposed again at the new epoch; one the policy no
    /// longer allows ends.
    pub(super) fn stage_renew_group_leave(
        &self,
        command_id: &str,
        engine: &mut GroupEngine,
        mls_storage: &mut TransactionalOpenMlsStorage,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let group_id = engine.group_id().as_bytes().to_vec();
        let Some(index) = candidate
            .pending_group_leaves
            .iter()
            .position(|pending| pending.group_id == group_id)
        else {
            return Ok(());
        };
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if !engine.policy().members().contains(&local_identity) || engine.policy().dissolved() {
            candidate.pending_group_leaves.remove(index);
            return Ok(());
        }
        match self.leave_entry(&format!("{command_id}:leave"), engine, mls_storage) {
            Ok((item, proposal)) => {
                output.outbound.push(item);
                candidate.pending_group_leaves[index].proposal = proposal;
                Ok(())
            }
            Err(Error::GroupPolicy(_)) => {
                candidate.pending_group_leaves.remove(index);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// This member's self-remove proposal at the engine's epoch, as a group
    /// relay entry, and the proposal itself.
    fn leave_entry(
        &self,
        item_id: &str,
        engine: &mut GroupEngine,
        mls_storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<(OutboundItem, Vec<u8>), Error> {
        let entry = engine.leave_entry(&self.identity, mls_storage)?;
        let item = OutboundItem {
            inner: proto::OutboundItem {
                item_id: item_id.to_owned(),
                kind: proto::OutboundKind::GroupMessage as i32,
                relay_url: engine.policy().relay_url().to_owned(),
                destination: engine.policy().coordination_id().to_vec(),
                payload: entry.encode(),
                local_only: false,
                ..Default::default()
            },
        };
        Ok((item, entry.ciphertext().to_vec()))
    }

    /// An admin commits a member's self-remove proposal read from the group
    /// relay. Other members, and an admin that is itself leaving, ignore it.
    pub(in crate::client::transaction) fn stage_apply_group_leave(
        &self,
        command_id: &str,
        stored: &proto::StoredGroup,
        entry: &GroupCiphertext,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let committer = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if !policy.is_admin(committer)
            || candidate
                .pending_group_leaves
                .iter()
                .any(|pending| pending.group_id == stored.group_id)
        {
            return Ok(false);
        }
        if candidate
            .pending_group_mutations
            .iter()
            .any(|pending| pending.group_id == stored.group_id)
        {
            return Err(Error::Mls("group mutation already pending"));
        }
        let mut mls_storage =
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let pending =
            engine.stage_leave_candidate(&self.identity, &mut mls_storage, entry.ciphertext())?;
        let coordinator_candidate = GroupMutationCandidate::new(
            vec![entry.ciphertext().to_vec()],
            pending.commit().to_vec(),
        )?
        .encode();
        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        candidate
            .pending_group_mutations
            .push(pending_group_mutation(
                stored.group_id.clone(),
                stored.epoch,
                &pending,
                Vec::new(),
                Vec::new(),
                coordinator_candidate.clone(),
            ));
        output.outbound.push(coordinator_submission(
            command_id,
            stored,
            engine.policy().coordination_id(),
            coordinator_candidate,
        ));
        Ok(true)
    }
}
