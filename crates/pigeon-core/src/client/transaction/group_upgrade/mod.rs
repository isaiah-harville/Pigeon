// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Upgrades a group of devices to a new group of linked people (ADR 0024). The owner
//! agrees. The offer waits until every member's client showed that it reads such
//! groups, and the new group until each has answered. Then the old one is closed.

mod answers;
mod notes;
mod proof;
mod steps;

use std::collections::BTreeSet;

use super::PigeonClient;
use super::checkpoint::find_open_group;
use super::persons::own_links;
use crate::Error;
use crate::client::ClientOutput;
use crate::directory::LINKED_DIRECTORY;
use crate::group::{AuthenticatedGroupMessage, GroupApplication, PigeonGroupPolicy, PolicyError};
use crate::identity::{LeafSupport, MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{IDENTITY_KEY_BYTES, MAX_GROUP_MEMBERS, MEMBER_ID_BYTES, proto};
use answers::Answers;
use proto::group_upgrade_note::Body as Note;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn stage_start_group_upgrade(
        &self,
        start: &proto::UpgradeGroup,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        if own_upgrade(candidate, &start.group_id).is_some() {
            return Ok(false);
        }
        let stored = find_open_group(candidate, &start.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let is_upgrading = self
            .followed_upgrade(candidate, &stored, &policy)?
            .is_some();
        if policy.persons().is_some() || self.owner_claim(candidate, &policy)?.is_none() {
            return Err(PolicyError::Unauthorized.into());
        }
        if is_upgrading {
            return Err(Error::GroupBusy("group upgrade"));
        }
        let (mut new_group_id, mut coordination_id) = ([0; 32], [0; 32]);
        getrandom::getrandom(&mut new_group_id).map_err(|_| Error::Entropy)?;
        getrandom::getrandom(&mut coordination_id).map_err(|_| Error::Entropy)?;
        candidate
            .pending_group_upgrades
            .retain(|own| own.group_id != start.group_id);
        candidate
            .pending_group_upgrades
            .push(proto::PendingGroupUpgrade {
                group_id: start.group_id.clone(),
                new_group_id: new_group_id.to_vec(),
                coordination_id: coordination_id.to_vec(),
                coordinator_public_key: start.coordinator_public_key.clone(),
                ..Default::default()
            });
        Ok(true)
    }

    pub(super) fn stage_cancel_group_upgrade(
        &self,
        cancel: &proto::CancelGroupUpgrade,
        candidate: &mut proto::ClientCheckpoint,
    ) -> bool {
        let Some(at) = own_upgrade(candidate, &cancel.group_id) else {
            return false;
        };
        candidate.pending_group_upgrades[at].is_cancelled = true;
        true
    }

    /// Whether every member can read a note about the upgrade. One who was added
    /// meanwhile may not.
    fn can_all_read(
        &self,
        state: &proto::ClientCheckpoint,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
    ) -> Result<bool, Error> {
        let others = self.others_to_upgrade(state, policy, &self.answers_to(state, None)?)?;
        Ok(others
            .iter()
            .all(|member| is_named(&stored.reading_member_ids, member)))
    }

    pub(super) fn reads_linked_groups(
        &self,
        state: &proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        let support = self.own_support(state, LINKED_DIRECTORY)?;
        Ok(matches!(support, LeafSupport::Linked(_)))
    }

    fn stage_upgrade_note(
        &self,
        item_id: &str,
        group_id: &[u8],
        note: Note,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let note = proto::GroupUpgradeNote { body: Some(note) };
        self.queue_in_closed_group(
            item_id,
            group_id,
            GroupApplication::Upgrade(note),
            candidate,
            output,
        )
    }

    /// Who else has to come along: every other member, but for devices that were
    /// removed from their person.
    fn others_to_upgrade(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        answers: &Answers,
    ) -> Result<Vec<MemberId>, Error> {
        let local = self.member_id()?;
        let mut others = Vec::new();
        for member in policy.members().iter().map(MemberId::of) {
            if member != local
                && !self.knows_removed(state, &member)?
                && !answers.is_removed(&member)
            {
                others.push(member);
            }
        }
        Ok(others)
    }

    fn read_answers(
        &self,
        state: &proto::ClientCheckpoint,
        stored: &[Vec<u8>],
    ) -> Result<Answers, Error> {
        let local = self.member_id()?;
        let own = own_links(state)?.filter(|own| own.current().contains(&local));
        Answers::read(local, own.as_ref(), stored)
    }

    /// The answers. A device that is known to be removed, also by the person it names
    /// itself, is left out and says nothing about the others any more.
    fn answers_to(
        &self,
        state: &proto::ClientCheckpoint,
        own: Option<&proto::PendingGroupUpgrade>,
    ) -> Result<Answers, Error> {
        let mut answers = self.read_answers(state, own.map_or(&[], |own| &own.join_materials))?;
        let mut removed = Vec::new();
        for member in answers.members() {
            let person = match answers.person_of(&member) {
                Some(id) => self.person_in(state, &id)?,
                None => None,
            };
            let linked = person.as_ref().and_then(|person| person.linked());
            if linked.is_some_and(|linked| linked.is_removed(&member))
                || self.knows_removed(state, &member)?
            {
                removed.push(member);
            }
        }
        answers.leave_out(removed);
        Ok(answers)
    }

    /// Forgets what a member who left was asked and answered. One who is added again
    /// has to be asked again. This is kept, whatever the next step runs into.
    fn forget_who_left(
        &self,
        group: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let mut upgrades = candidate.pending_group_upgrades.iter();
        let Some(at) = upgrades.position(|own| own.group_id == group.group_id) else {
            return Ok(());
        };
        let policy = PigeonGroupPolicy::decode(&group.policy)?;
        let members: BTreeSet<_> = policy.members().iter().map(MemberId::of).collect();
        let is_here = |id: &MemberId| members.contains(id);
        let own = candidate.pending_group_upgrades[at].clone();
        let mut answers = self.read_answers(candidate, &own.join_materials)?;
        answers.retain_members(is_here);
        let own = &mut candidate.pending_group_upgrades[at];
        own.join_materials = answers.encode();
        own.asked_member_ids
            .retain(|id| MemberId::from_bytes(id).is_ok_and(|id| is_here(&id)));
        Ok(())
    }

    /// The upgrade of someone else's that this member goes along with. One whose
    /// device is gone does not count.
    fn followed_upgrade<'a>(
        &self,
        state: &proto::ClientCheckpoint,
        stored: &'a proto::StoredGroup,
        policy: &PigeonGroupPolicy,
    ) -> Result<Option<&'a proto::StoredGroupUpgrade>, Error> {
        let Some(followed) = stored.upgrade.as_ref().filter(|followed| !followed.is_done) else {
            return Ok(None);
        };
        let by = MemberId::from_bytes(&followed.upgraded_by)?;
        let is_here = policy.members().iter().map(MemberId::of).any(|id| id == by);
        Ok((is_here && !self.knows_removed(state, &by)?).then_some(followed))
    }

    pub(super) fn group_upgrade_state(
        &self,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
    ) -> Result<proto::GroupUpgradeState, Error> {
        use proto::GroupUpgradeStep as Step;
        let state = &self.state;
        let step = |step: Step| proto::GroupUpgradeState {
            step: step as i32,
            ..Default::default()
        };
        if policy.persons().is_some() {
            return Ok(proto::GroupUpgradeState {
                other_group_id: stored.upgraded_from.clone(),
                ..step(Step::NotNeeded)
            });
        }
        if let Some(done) = stored.upgrade.as_ref().filter(|known| known.is_done) {
            return Ok(proto::GroupUpgradeState {
                other_group_id: done.new_group_id.clone(),
                ..step(Step::Upgraded)
            });
        }
        let own = own_upgrade(state, &stored.group_id).map(|at| &state.pending_group_upgrades[at]);
        if own.is_none() && self.followed_upgrade(state, stored, policy)?.is_some() {
            return Ok(step(Step::Started));
        }
        let local = self.member_id()?;
        let is_member = policy
            .members()
            .iter()
            .any(|key| MemberId::of(key) == local);
        if policy.dissolved() || !is_member {
            return Ok(step(Step::NotAllowed));
        }
        if own.is_none() && self.owner_claim(state, policy)?.is_none() {
            return Ok(step(Step::NotAllowed));
        }
        let answers = self.answers_to(state, own)?;
        let is_ready = |member: &MemberId| match own {
            Some(own) if !own.asked_member_ids.is_empty() => answers.has(member),
            _ => is_named(&stored.reading_member_ids, member),
        };
        let mut waiting = self.others_to_upgrade(state, policy, &answers)?;
        waiting.retain(|member| !is_ready(member));
        let is_waiting = |key: &&crate::SigningPublicKey| waiting.contains(&MemberId::of(key));
        Ok(proto::GroupUpgradeState {
            waiting_identities: policy
                .members()
                .iter()
                .filter(is_waiting)
                .map(|key| key.to_vec())
                .collect(),
            is_own: own.is_some(),
            ..step(if own.is_some() {
                Step::Started
            } else {
                Step::Ready
            })
        })
    }
}

pub(super) fn has_upgraded(stored: &proto::StoredGroup) -> bool {
    stored.upgrade.as_ref().is_some_and(|known| known.is_done)
}

fn own_upgrade(state: &proto::ClientCheckpoint, group_id: &[u8]) -> Option<usize> {
    let mut upgrades = state.pending_group_upgrades.iter();
    upgrades.position(|own| own.group_id == group_id && !own.is_cancelled)
}

fn is_named(ids: &[Vec<u8>], member: &MemberId) -> bool {
    ids.iter().any(|id| id.as_slice() == member.as_bytes())
}

pub(super) fn note_reader(
    candidate: &mut proto::ClientCheckpoint,
    policy: &PigeonGroupPolicy,
    received: &AuthenticatedGroupMessage,
) {
    if policy.persons().is_some() {
        return;
    }
    let group_id = policy.group_id();
    let stored = candidate
        .groups
        .iter_mut()
        .find(|stored| stored.group_id == group_id.as_bytes());
    let Some(stored) = stored else {
        return;
    };
    let members: BTreeSet<_> = policy.members().iter().map(MemberId::of).collect();
    let sender = MemberId::of(&received.sender_identity());
    stored.reading_member_ids.retain(|id| {
        MemberId::from_bytes(id).is_ok_and(|id| id != sender && members.contains(&id))
    });
    if received.reads_linked_devices() && members.contains(&sender) {
        stored.reading_member_ids.push(sender.as_bytes().to_vec());
    }
}

pub(super) fn are_well_formed(state: &proto::ClientCheckpoint) -> bool {
    let are_members = |ids: &[Vec<u8>]| {
        ids.len() <= MAX_GROUP_MEMBERS && ids.iter().all(|id| id.len() == MEMBER_ID_BYTES)
    };
    let are_groups_valid = state.groups.iter().all(|stored| {
        are_members(&stored.reading_member_ids)
            && matches!(stored.upgraded_from.len(), 0 | 32)
            && stored.admins_to_promote.len() <= MAX_GROUP_MEMBERS
            && stored
                .admins_to_promote
                .iter()
                .all(|key| key.len() == IDENTITY_KEY_BYTES)
            && stored.upgrade.as_ref().is_none_or(|known| {
                known.new_group_id.len() == 32
                    && matches!(known.answered_as().len(), 0 | 32)
                    && known.upgraded_by.len() == MEMBER_ID_BYTES
                    && are_members(&known.untold_member_ids)
                    && are_members(&known.removed_ids)
            })
    });
    are_groups_valid
        && state.pending_group_upgrades.iter().all(|own| {
            own.group_id.len() == 32
                && own.new_group_id.len() == 32
                && own.coordination_id.len() == 32
                && own.coordinator_public_key.len() == IDENTITY_KEY_BYTES
                && are_members(&own.asked_member_ids)
                && own.join_materials.len() < MAX_GROUP_MEMBERS
        })
}
