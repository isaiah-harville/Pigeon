// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A member's own removal, which an admin commits, and the check that a commit's
//! MLS proposals are exactly the policy change it claims.

use std::collections::BTreeSet;

use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use tls_codec::Deserialize;

use super::roster::{credential_member, indexed_member, member_index};
use crate::Error;
use crate::group::PigeonGroupPolicy;
use crate::identity::{MemberId, SigningPublicKey};

/// The member whose own removal, proposed by it, `staged` includes.
pub(super) fn departing_member(
    group: &MlsGroup,
    policy: &PigeonGroupPolicy,
    staged: &StagedCommit,
    committer: SigningPublicKey,
) -> Result<Option<SigningPublicKey>, Error> {
    let mut departing = None;
    for removal in staged.remove_proposals() {
        let Sender::Member(sender) = removal.sender() else {
            return Err(Error::InvalidSignature);
        };
        let proposer = indexed_member(group, policy, *sender)?;
        if proposer == committer {
            continue;
        }
        let removed = indexed_member(group, policy, removal.remove_proposal().removed())?;
        if proposer != removed || departing.replace(removed).is_some() {
            return Err(Error::InvalidSignature);
        }
    }
    Ok(departing)
}

/// Checks that `staged` adds and removes exactly the leaves by which `next`
/// differs from `prior`.
pub(super) fn validate_membership_proposals(
    group: &MlsGroup,
    prior: &PigeonGroupPolicy,
    next: &PigeonGroupPolicy,
    staged: &StagedCommit,
) -> Result<(), Error> {
    let added = staged
        .add_proposals()
        .map(|add| {
            MemberId::from_credential(add.add_proposal().key_package().leaf_node().credential())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let removed = staged
        .remove_proposals()
        .map(|removal| {
            indexed_member(group, prior, removal.remove_proposal().removed())
                .map(|member| MemberId::of(&member))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ids = |policy: &PigeonGroupPolicy| -> BTreeSet<_> {
        policy.members().iter().map(MemberId::of).collect()
    };
    let (before, after) = (ids(prior), ids(next));
    let is_exactly = |proposed: &[MemberId], expected: BTreeSet<MemberId>| {
        proposed.len() == expected.len() && proposed.iter().all(|id| expected.contains(id))
    };
    if is_exactly(&added, &after - &before) && is_exactly(&removed, &before - &after) {
        Ok(())
    } else {
        Err(Error::InvalidSignature)
    }
}

/// Takes this member's own self-remove proposal out of the store, because its own
/// commit cannot carry it. [`restore_own_leave`] puts it back: another member's
/// commit still can.
pub(super) fn take_own_leave(
    group: &mut MlsGroup,
    provider: &impl OpenMlsProvider,
) -> Result<Option<QueuedProposal>, Error> {
    let own = Sender::Member(group.own_leaf_index());
    let leave = group
        .pending_proposals()
        .find(|queued| *queued.sender() == own)
        .cloned();
    let Some(leave) = leave else {
        return Ok(None);
    };
    group
        .remove_pending_proposal(provider.storage(), leave.proposal_reference_ref())
        .map_err(|_| Error::Mls("set own leave aside"))?;
    Ok(Some(leave))
}

pub(super) fn restore_own_leave(
    group: &mut MlsGroup,
    provider: &impl OpenMlsProvider,
    leave: Option<QueuedProposal>,
) -> Result<(), Error> {
    leave.map_or(Ok(()), |leave| {
        group
            .store_pending_proposal(provider.storage(), leave)
            .map_err(|_| Error::Mls("restore own leave"))
    })
}

/// Puts a member's proposal to remove itself in the MLS proposal store, whose
/// proposals the next commit includes.
pub(super) fn queue_self_remove(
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
    let departing = credential_member(policy, processed.credential())?;
    let ProcessedMessageContent::ProposalMessage(queued) = processed.into_content() else {
        return Err(Error::Mls("self-remove input was not a proposal"));
    };
    let departing_index = member_index(group, departing)?;
    let is_self_remove = matches!(
        (queued.proposal(), queued.sender()),
        (Proposal::Remove(remove), Sender::Member(sender))
            if remove.removed() == departing_index && *sender == departing_index
    );
    if !is_self_remove {
        return Err(Error::InvalidSignature);
    }
    group
        .store_pending_proposal(provider.storage(), *queued)
        .map_err(|_| Error::Mls("store self-remove proposal"))?;
    Ok(departing)
}
