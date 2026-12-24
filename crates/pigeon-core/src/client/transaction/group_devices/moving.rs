// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking a group out of the hands of its lost admin devices. The relay goes on
//! trusting their capabilities, so the change that removes them also moves the
//! group to another mailbox on the same relay: register it, and once the relay
//! has it, submit the change to the old one, whose order every member follows.

use super::sync::Step;
use crate::Error;
use crate::client::transaction::GROUP_SECURITY_UNREAD_MAILBOX_CODE;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::open_mls;
use crate::client::transaction::group_invitation::is_group_free;
use crate::client::transaction::group_join::release_deferred_events;
use crate::client::transaction::group_messaging::security_warning;
use crate::client::transaction::group_policy::{StagedAddition, coordinator_submission};
use crate::client::transaction::snapshot::pending_active_capability_id;
use crate::client::{ClientOutput, OutboundItem};
use crate::directory::DeviceEvidence;
use crate::group::{
    ChangeEvidence, GroupEngine, GroupRelayRegistration, PendingMutation, PigeonGroupPolicy,
    relay_capability_id,
};
use crate::identity::{IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::{MlsScope, StateStore};
use crate::wire::proto;

/// The relay keeps a mailbox this long after its last use.
const KEEP_FORMER_MAILBOX_MS: i64 = 30 * 24 * 3600 * 1000;
const MAX_FORMER_MAILBOXES: usize = 4;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// The evidence by which this member may remove every admin device, if what it
    /// holds names none of them any more.
    pub(super) fn lost_admin_evidence(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
    ) -> Result<Option<Vec<DeviceEvidence>>, Error> {
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if policy.commits_requests(local) {
            return Ok(None);
        }
        if policy.persons().is_some_and(|persons| persons.are_linked()) {
            return self.lost_admin_statements(state, policy);
        }
        let mut lists = Vec::new();
        for person in policy.admin_persons() {
            let Some(list) = self.vouched_list(state, &person)? else {
                return Ok(None);
            };
            lists.push(DeviceEvidence::Listed(list));
        }
        Ok(policy.loses_admins_to(&lists).then_some(lists))
    }

    pub(super) fn stage_drop_lost_admins(
        &self,
        step: &Step,
        evidence: Vec<DeviceEvidence>,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if !is_group_free(candidate, &step.stored.group_id) {
            return Ok(());
        }
        let mut coordination_id = [0; 32];
        getrandom::getrandom(&mut coordination_id).map_err(|_| Error::Entropy)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&step.stored.group_id))?;
        let mut engine =
            GroupEngine::restore(&mls_storage, step.policy.clone(), step.stored.epoch)?;
        let pending = engine.stage_drop_lost_admins(
            &self.identity,
            &mut mls_storage,
            evidence.clone(),
            coordination_id,
        )?;
        let staged = StagedAddition {
            mls_storage,
            pending,
            destinations: Vec::new(),
            package_hashes: Vec::new(),
            evidence: ChangeEvidence::of_devices(evidence),
        };
        self.stage_group_addition(step.command_id, &step.stored, staged, candidate, output)
    }

    /// Registers the mailbox that the last pending change moves the group to, and
    /// makes the change wait for it. Returns whether it moves the group.
    pub(in crate::client::transaction) fn stage_register_move(
        &self,
        command_id: &str,
        prior: &PigeonGroupPolicy,
        pending: &PendingMutation,
        stored: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let next = pending.next_policy();
        if next.coordination_id() == prior.coordination_id() {
            return Ok(false);
        }
        let epoch = stored.epoch.checked_add(1).ok_or(Error::Serialization)?;
        let registration = GroupRelayRegistration::create(&self.identity, next, epoch)?;
        let item_id = format!("{command_id}:register-move");
        candidate
            .pending_group_mutations
            .iter_mut()
            .find(|mutation| mutation.group_id == stored.group_id)
            .ok_or(Error::Serialization)?
            .registration_item_id
            .clone_from(&item_id);
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id,
                kind: proto::OutboundKind::GroupRelayRegistration as i32,
                relay_url: next.relay_url().to_owned(),
                destination: next.coordination_id().to_vec(),
                payload: registration.encode(),
                ..Default::default()
            },
        });
        Ok(true)
    }
}

/// Submits each change whose mailbox the relay registered, by the item ids the
/// host acknowledged.
pub(in crate::client::transaction) fn submit_registered(
    delivered: &[String],
    candidate: &proto::ClientCheckpoint,
    output: &mut ClientOutput,
) -> Result<(), Error> {
    for mutation in &candidate.pending_group_mutations {
        let id = &mutation.registration_item_id;
        let is_pending = |item: &proto::OutboundItem| item.item_id == *id;
        if id.is_empty()
            || !delivered.contains(id)
            || !candidate.pending_outbound.iter().any(is_pending)
        {
            continue;
        }
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id == mutation.group_id)
            .ok_or(Error::InvalidKey)?;
        output.outbound.push(coordinator_submission(
            id,
            stored,
            PigeonGroupPolicy::decode(&stored.policy)?.coordination_id(),
            mutation.coordinator_candidate.clone(),
        ));
    }
    Ok(())
}

/// Gives up a mailbox the group left, before its time, and warns that some
/// messages in it may never have been read. Returns whether it was still kept.
pub(in crate::client::transaction) fn close_former_mailbox(
    command_id: &str,
    close: &proto::CloseFormerGroupMailbox,
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
) -> Result<bool, Error> {
    let stored = candidate
        .groups
        .iter_mut()
        .find(|stored| stored.group_id == close.group_id)
        .ok_or(Error::InvalidKey)?;
    let kept = stored.former_mailboxes.len();
    stored
        .former_mailboxes
        .retain(|former| former.coordination_id != close.coordination_id);
    if stored.former_mailboxes.len() == kept {
        return Ok(false);
    }
    output.events.push(security_warning(
        format!("{command_id}:closed-mailbox"),
        stored,
        GROUP_SECURITY_UNREAD_MAILBOX_CODE,
        &close.coordination_id,
    ));
    Ok(true)
}

/// Goes on in the mailbox the group moved to. `moved` starts to read its order
/// at the beginning, what this member has yet to send goes there, and the old
/// mailbox stays readable for what others sent before they knew.
pub(in crate::client::transaction) fn follow_move(
    stored: &proto::StoredGroup,
    prior: &PigeonGroupPolicy,
    local: SigningPublicKey,
    now_ms: i64,
    candidate: &mut proto::ClientCheckpoint,
    moved: &mut proto::StoredGroup,
) -> Result<(), Error> {
    let former = prior.coordination_id();
    let capability_id = match pending_active_capability_id(candidate, prior.group_id()) {
        Some(active) => active.to_vec(),
        None => relay_capability_id(
            *prior.group_id().as_bytes(),
            former,
            stored.epoch,
            prior.revision(),
            prior.roster_hash(),
            prior
                .member_capability_key(local)
                .ok_or(Error::InvalidKey)?,
        )
        .to_vec(),
    };
    candidate.pending_outbound.retain(|item| {
        item.kind() != proto::OutboundKind::GroupRelayControl || item.destination != former
    });
    release_deferred_events(candidate, &stored.group_id);
    if moved.former_mailboxes.len() >= MAX_FORMER_MAILBOXES {
        moved.former_mailboxes.remove(0);
    }
    moved.former_mailboxes.push(proto::FormerGroupMailbox {
        coordination_id: former.to_vec(),
        relay_url: prior.relay_url().to_owned(),
        capability_id,
        until_ms: now_ms.saturating_add(KEEP_FORMER_MAILBOX_MS),
    });
    let destination = PigeonGroupPolicy::decode(&moved.policy)?.coordination_id();
    for item in &mut candidate.pending_outbound {
        let is_for_members = matches!(
            item.kind(),
            proto::OutboundKind::GroupMessage | proto::OutboundKind::GroupWelcomeDrop
        );
        if is_for_members && item.destination == former {
            item.destination = destination.to_vec();
        }
    }
    for pending in &mut candidate.pending_group_devices {
        if pending.group_id == stored.group_id {
            pending.materials.clear();
            pending.asked.clear();
            pending.sent.clear();
        }
    }
    Ok(())
}

pub(in crate::client::transaction) fn forget_former_mailboxes(
    candidate: &mut proto::ClientCheckpoint,
    now_ms: i64,
) {
    for group in &mut candidate.groups {
        group
            .former_mailboxes
            .retain(|former| former.until_ms > now_ms);
    }
}

pub(in crate::client::transaction) fn are_well_formed(
    mailboxes: &[proto::FormerGroupMailbox],
) -> bool {
    mailboxes.len() <= MAX_FORMER_MAILBOXES
        && mailboxes.iter().all(|former| {
            former.coordination_id.len() == 32
                && former.capability_id.len() == 32
                && crate::identity::is_relay_url(&former.relay_url)
        })
}
