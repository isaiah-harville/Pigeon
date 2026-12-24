// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What an upgrade does by itself once it can: the offer, a member's answer, the new
//! group, and its admins. Runs at the end of every transaction, so a relaunch
//! resumes it, and an answer that needs a key of a locked device waits.

use super::notes::{close, stored_in};
use super::{Note, is_named, own_upgrade};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{find_open_group, open_mls, save_mls};
use crate::client::transaction::group_invitation::is_group_free;
use crate::client::transaction::persons::own_links;
use crate::directory::LINKED_DIRECTORY;
use crate::group::{GroupId, PigeonGroupPolicy};
use crate::identity::{
    GroupJoinMaterial, GroupJoinRequest, IdentityPurpose, MemberId, SecureIdentity,
    SigningPublicKey,
};
use crate::storage::{MlsScope, StateStore};
use crate::wire::{fixed, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(in crate::client::transaction) fn stage_go_on_with_upgrades(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let groups = candidate.groups.iter().enumerate();
        let upgrading: Vec<_> = groups
            .filter(|(_, group)| has_step(candidate, group))
            .map(|(index, group)| (index, group.clone()))
            .collect();
        for (index, group) in &upgrading {
            let id = format!("{command_id}:upgrade:{index}");
            self.forget_who_left(group, candidate)?;
            let before = (candidate.clone(), output.clone());
            let is_own = |own: &&proto::PendingGroupUpgrade| own.group_id == group.group_id;
            let own = candidate.pending_group_upgrades.iter().find(is_own);
            let step = if own.is_some_and(|own| own.is_cancelled) {
                self.stage_end_upgrade(&id, group, candidate, output)
            } else if own.is_some() {
                self.stage_make_upgrade(&id, group, candidate, output)
            } else if group
                .upgrade
                .as_ref()
                .is_some_and(|known| !known.join_request.is_empty())
            {
                self.stage_answer_offer(&id, group, candidate, output)
            } else if !group.admins_to_promote.is_empty() {
                self.stage_promote_next(&id, group, candidate, output)
            } else {
                continue;
            };
            if step.is_err() {
                (*candidate, *output) = before;
            }
        }
        Ok(())
    }

    fn stage_make_upgrade(
        &self,
        command_id: &str,
        group: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let at = own_upgrade(candidate, &group.group_id).ok_or(Error::Serialization)?;
        let policy = PigeonGroupPolicy::decode(&group.policy)?;
        let own = candidate.pending_group_upgrades[at].clone();
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        if policy.dissolved()
            || !policy.members().contains(&local)
            || self.owner_claim(candidate, &policy)?.is_none()
        {
            candidate.pending_group_upgrades.remove(at);
            return Ok(());
        }
        let new_group_id = GroupId::from_bytes(fixed(&own.new_group_id, Error::Serialization)?);
        let coordination_id = fixed(&own.coordination_id, Error::Serialization)?;
        let is_valid = |answer: &GroupJoinMaterial| {
            answer
                .verify_for(local, new_group_id, coordination_id)
                .is_ok()
        };
        let mut answers = self.answers_to(candidate, Some(&own))?;
        let dropped = answers.drop_invalid(is_valid);
        let is_asked = |member: &MemberId| {
            is_named(&own.asked_member_ids, member) && !dropped.contains(member)
        };
        let others = self.others_to_upgrade(candidate, &policy, &answers)?;
        if !self.can_all_read(candidate, group, &policy)? {
            return Ok(());
        }
        let to_ask: Vec<_> = others
            .iter()
            .filter(|member| !is_asked(member))
            .map(|member| member.as_bytes().to_vec())
            .collect();
        if !to_ask.is_empty() {
            let own = &mut candidate.pending_group_upgrades[at];
            own.join_materials = answers.encode();
            own.asked_member_ids.retain(|id| !to_ask.contains(id));
            own.asked_member_ids.extend(to_ask.clone());
            return self.stage_offer(
                command_id,
                &policy,
                (new_group_id, coordination_id),
                to_ask,
                candidate,
                output,
            );
        }
        if !others.iter().all(|member| answers.has(member)) {
            return Ok(());
        }
        self.stage_make_new_group(
            command_id,
            &policy,
            &own,
            &answers.of(&others),
            candidate,
            output,
        )
    }

    fn stage_end_upgrade(
        &self,
        command_id: &str,
        group: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let mut upgrades = candidate.pending_group_upgrades.iter();
        let at = upgrades.position(|own| own.group_id == group.group_id);
        let at = at.ok_or(Error::Serialization)?;
        let policy = PigeonGroupPolicy::decode(&group.policy)?;
        let was_offered = !candidate.pending_group_upgrades[at]
            .asked_member_ids
            .is_empty();
        if was_offered && !self.can_all_read(candidate, group, &policy)? {
            return Ok(());
        }
        let new_group_id = candidate.pending_group_upgrades.remove(at).new_group_id;
        if !was_offered || find_open_group(candidate, &group.group_id).is_err() {
            return Ok(());
        }
        self.stage_upgrade_note(
            &format!("{command_id}:cancelled"),
            &group.group_id,
            Note::Cancelled(proto::GroupUpgradeCancelled { new_group_id }),
            candidate,
            output,
        )
    }

    fn stage_offer(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        (new_group_id, coordination_id): (GroupId, [u8; 32]),
        asked_member_ids: Vec<Vec<u8>>,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let claim = self.owner_claim(candidate, policy)?;
        let proof = self.prove(claim.ok_or(Error::InvalidSignature)?)?;
        let request = GroupJoinRequest::create(
            &self.identity,
            new_group_id,
            coordination_id,
            policy.relay_url(),
        )?
        .in_directory(LINKED_DIRECTORY);
        self.stage_upgrade_note(
            &format!("{command_id}:offer"),
            policy.group_id().as_bytes(),
            Note::Offer(proto::GroupUpgradeOffer {
                join_request: request.encode(),
                asked_member_ids,
                linked_devices: proof.linked_devices,
                owner_word: proof.owner_word,
            }),
            candidate,
            output,
        )
    }

    fn stage_make_new_group(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        own: &proto::PendingGroupUpgrade,
        answers: &[GroupJoinMaterial],
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        self.founding_persons(candidate, answers)?;
        let draft = proto::PendingGroupCreation {
            command_id: command_id.to_owned(),
            name: policy.name().to_owned(),
            member_identities: answers
                .iter()
                .map(|answer| answer.member_identity().to_vec())
                .collect(),
            relay_url: policy.relay_url().to_owned(),
            join_materials: answers.iter().map(GroupJoinMaterial::encode).collect(),
            join_request_ids: Vec::new(),
            coordinator_public_key: own.coordinator_public_key.clone(),
            group_id: own.new_group_id.clone(),
            coordination_id: own.coordination_id.clone(),
        };
        self.finish_group_creation(command_id, draft, candidate, output)?;
        let old_id = policy.group_id();
        let new = stored_in(candidate, &own.new_group_id)?;
        new.upgraded_from = old_id.as_bytes().to_vec();
        new.admins_to_promote = policy.admins().iter().map(|admin| admin.to_vec()).collect();
        let upgraded = proto::StoredGroupUpgrade {
            new_group_id: own.new_group_id.clone(),
            upgraded_by: self.member_id()?.as_bytes().to_vec(),
            join_request: Vec::new(),
            is_done: true,
            has_joined: true,
            answered_as: None,
            removed_ids: Vec::new(),
            untold_member_ids: answers
                .iter()
                .map(|answer| MemberId::of(&answer.member_identity()).as_bytes().to_vec())
                .collect(),
        };
        stored_in(candidate, old_id.as_bytes())?.upgrade = Some(upgraded);
        close(candidate, old_id);
        Ok(())
    }

    /// Answers an offer, and again when this user's devices changed since. A device
    /// that was removed from its person has no answer to give.
    fn stage_answer_offer(
        &self,
        command_id: &str,
        group: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let policy = PigeonGroupPolicy::decode(&group.policy)?;
        let Some(known) = self.followed_upgrade(candidate, group, &policy)? else {
            return Ok(());
        };
        if !self.can_all_read(candidate, group, &policy)? {
            return Ok(());
        }
        let own_devices = own_links(candidate)?;
        let local = self.member_id()?;
        let is_removed = own_devices
            .as_ref()
            .is_some_and(|own| !own.current().contains(&local));
        let answer_as = own_devices.map_or_else(Vec::new, |own| own.digest().to_vec());
        if is_removed || known.answered_as.as_ref() == Some(&answer_as) {
            return Ok(());
        }
        let request = GroupJoinRequest::decode(&known.join_request)?;
        let mut mls_storage = open_mls(candidate, MlsScope::groups([]).and_key_packages())?;
        let material = self.issue_join_material(&request, candidate, &mut mls_storage)?;
        save_mls(candidate, &mls_storage)?;
        self.stage_upgrade_note(
            &format!("{command_id}:answer"),
            &group.group_id,
            Note::Answer(proto::GroupUpgradeAnswer {
                join_material: material.encode(),
            }),
            candidate,
            output,
        )?;
        if let Some(known) = &mut stored_in(candidate, &group.group_id)?.upgrade {
            known.answered_as = Some(answer_as);
        }
        Ok(())
    }

    /// Tells those who came along where their Welcome is, in the old group, because
    /// not each of them has a chat with this one. Returns false for a Welcome of
    /// anyone else. A group that cannot be written to now keeps the copies.
    pub(in crate::client::transaction) fn stage_welcome_in_replaced_group(
        &self,
        kept: &proto::PendingGroupWelcome,
        copies: &[proto::PendingWelcomeCopy],
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let member_ids = copies
            .iter()
            .map(|copy| {
                let key = SigningPublicKey::from_bytes(&copy.destination)?;
                Ok(MemberId::of(&key).as_bytes().to_vec())
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let local = self.member_id()?;
        let old = candidate.groups.iter().find_map(|old| {
            let upgraded = old.upgrade.as_ref()?;
            let is_own = upgraded.is_done && upgraded.upgraded_by == local.as_bytes();
            (is_own && upgraded.new_group_id == kept.group_id).then_some((&old.group_id, upgraded))
        });
        let (Some((old_id, upgraded)), Some(first)) = (old, copies.first()) else {
            return Ok(false);
        };
        if !member_ids
            .iter()
            .all(|id| upgraded.untold_member_ids.contains(id))
        {
            return Ok(false);
        }
        let old_id = old_id.clone();
        let sent = self.stage_upgrade_note(
            &first.item_id,
            &old_id,
            Note::Upgraded(proto::GroupUpgraded {
                new_group_id: kept.group_id.clone(),
                notice: kept.notice.clone(),
                member_ids: member_ids.clone(),
            }),
            candidate,
            output,
        );
        if sent.is_ok() {
            if let Some(upgraded) = &mut stored_in(candidate, &old_id)?.upgrade {
                upgraded
                    .untold_member_ids
                    .retain(|id| !member_ids.contains(id));
            }
        } else if let Some(waiting) = candidate
            .pending_group_welcomes
            .iter_mut()
            .find(|waiting| waiting.drop_item_id == kept.drop_item_id)
        {
            waiting.copies.extend_from_slice(copies);
        }
        Ok(true)
    }

    /// Makes one more admin of the old group an admin here, once the group is free.
    /// Those who are one already, or did not come along, are passed over.
    fn stage_promote_next(
        &self,
        command_id: &str,
        group: &proto::StoredGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let is_filling = candidate
            .pending_group_invitations
            .iter()
            .any(|pending| pending.group_id == group.group_id);
        if is_filling || !is_group_free(candidate, &group.group_id) {
            return Ok(());
        }
        let policy = PigeonGroupPolicy::decode(&group.policy)?;
        let is_in = |keys: &[SigningPublicKey], key: &Vec<u8>| {
            keys.iter().any(|known| known.as_slice() == key.as_slice())
        };
        let stored = stored_in(candidate, &group.group_id)?;
        stored
            .admins_to_promote
            .retain(|key| is_in(policy.members(), key) && !is_in(policy.admins(), key));
        let Some(subject_identity) = stored.admins_to_promote.first().cloned() else {
            return Ok(());
        };
        let change = proto::ChangeGroupPolicy {
            group_id: group.group_id.clone(),
            kind: proto::GroupPolicyChangeKind::AdminPromoted as i32,
            subject_identity,
            ..Default::default()
        };
        self.stage_change_group_policy(command_id, &change, candidate, output)
    }
}

/// Whether an upgrade may go on in `group`. Most groups have none, and trying a step
/// copies the whole checkpoint.
fn has_step(state: &proto::ClientCheckpoint, group: &proto::StoredGroup) -> bool {
    let mut own = state.pending_group_upgrades.iter();
    own.any(|own| own.group_id == group.group_id)
        || !group.admins_to_promote.is_empty()
        || group
            .upgrade
            .as_ref()
            .is_some_and(|known| !known.join_request.is_empty())
}
