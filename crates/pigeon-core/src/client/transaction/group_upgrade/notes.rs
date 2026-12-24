// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What members send each other in the old group while it upgrades.

use super::{Note, has_upgraded, is_named, own_upgrade};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::find_stored_group;
use crate::client::transaction::group_welcome::stage_fetch_welcome;
use crate::client::transaction::pairwise::is_blocked;
use crate::directory::{LINKED_DIRECTORY, SpokenDevices};
use crate::group::{AuthenticatedGroupMessage, GroupEngine, GroupId, PigeonGroupPolicy};
use crate::identity::{
    GroupInviteTicket, GroupJoinMaterial, GroupJoinRequest, MemberId, SecureIdentity,
    SigningPublicKey,
};
use crate::storage::StateStore;
use crate::wire::{fixed, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Takes in a note about upgrading the group. One from a member who may not send
    /// it changes nothing.
    pub(in crate::client::transaction) fn stage_apply_upgrade_note(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        received: &AuthenticatedGroupMessage,
        note: &proto::GroupUpgradeNote,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if policy.persons().is_some() || !self.reads_linked_groups(candidate)? {
            return Ok(());
        }
        let (group_id, sender) = (policy.group_id(), received.sender_identity());
        let stored = find_stored_group(candidate, group_id.as_bytes())?;
        if has_upgraded(&stored) && !matches!(&note.body, Some(Note::Upgraded(_))) {
            return Ok(());
        }
        match note.body.as_ref().ok_or(Error::MalformedBundle)? {
            Note::Offer(offer) => {
                self.stage_take_upgrade_offer(&stored, policy, received, offer, candidate)
            }
            Note::Answer(answer) => {
                let material = GroupJoinMaterial::decode(&answer.join_material)?;
                self.stage_take_upgrade_answer(&stored.group_id, sender, material, candidate)
            }
            Note::Upgraded(upgraded) => {
                self.stage_follow_upgrade(command_id, policy, sender, upgraded, candidate, output)
            }
            Note::Cancelled(cancelled) => {
                let by = MemberId::of(&sender);
                let stored = stored_in(candidate, &stored.group_id)?;
                stored.upgrade = stored.upgrade.take().filter(|known| {
                    known.upgraded_by != by.as_bytes()
                        || known.new_group_id != cancelled.new_group_id
                });
                Ok(())
            }
        }
    }

    /// Of two devices of the owner's that upgrade the group at the same time, the one
    /// with the lower member id goes on. It makes an offer only once every member
    /// can read it.
    fn stage_take_upgrade_offer(
        &self,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
        received: &AuthenticatedGroupMessage,
        offer: &proto::GroupUpgradeOffer,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let sender = received.sender_identity();
        let (by, local) = (MemberId::of(&sender), self.member_id()?);
        let request = GroupJoinRequest::decode(&offer.join_request)?;
        if request.requester_identity() != sender
            || request.owner_identity() != sender
            || request.relay_url() != policy.relay_url()
            || request.directory() != LINKED_DIRECTORY
        {
            return Err(Error::InvalidSignature);
        }
        if by == local
            || !is_named(&offer.asked_member_ids, &local)
            || is_blocked(candidate, by)
            || !self.may_upgrade(candidate, policy, sender, offer)?
        {
            return Ok(());
        }
        let id = request.group_id();
        let mut groups = candidate.groups.iter();
        let mut own_upgrades = candidate.pending_group_upgrades.iter();
        if groups.any(|group| group.group_id == id.as_bytes())
            || own_upgrades.any(|own| own.new_group_id == id.as_bytes())
        {
            return Err(Error::InvalidSignature);
        }
        let removed_ids = removed_by(offer, &by, policy)?;
        let is_kept = match self.followed_upgrade(candidate, stored, policy)? {
            Some(known) => {
                let other = MemberId::from_bytes(&known.upgraded_by)?;
                is_named(&known.removed_ids, &by) || other < by && !is_named(&removed_ids, &other)
            }
            None => false,
        };
        let own = own_upgrade(candidate, &stored.group_id);
        if is_kept || own.is_some() && local < by {
            return Ok(());
        }
        if let Some(at) = own {
            candidate.pending_group_upgrades.remove(at);
        }
        let updated = stored_in(candidate, &stored.group_id)?;
        let is_current = received.epoch() == stored.epoch;
        let members = policy.members().iter().map(MemberId::of);
        updated.reading_member_ids = members
            .filter(|member| {
                is_current
                    || *member == by
                    || is_named(&offer.asked_member_ids, member)
                    || is_named(&stored.reading_member_ids, member)
            })
            .map(|member| member.as_bytes().to_vec())
            .collect();
        updated.upgrade = Some(proto::StoredGroupUpgrade {
            new_group_id: request.group_id().as_bytes().to_vec(),
            upgraded_by: by.as_bytes().to_vec(),
            join_request: offer.join_request.clone(),
            removed_ids,
            ..Default::default()
        });
        Ok(())
    }

    /// Takes an answer. One to someone else's offer shows that the member goes along
    /// with that, so what they answered here before does not count any more.
    fn stage_take_upgrade_answer(
        &self,
        group_id: &[u8],
        sender: SigningPublicKey,
        material: GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let Some(at) = own_upgrade(candidate, group_id) else {
            return Ok(());
        };
        let own = candidate.pending_group_upgrades[at].clone();
        let by = MemberId::of(&sender);
        if !is_named(&own.asked_member_ids, &by) {
            return Ok(());
        }
        let mut answers = self.read_answers(candidate, &own.join_materials)?;
        if material.member_keys().group_id().as_bytes().as_slice() != own.new_group_id {
            answers.retain_members(|member| *member != by);
            candidate.pending_group_upgrades[at].join_materials = answers.encode();
            return Ok(());
        }
        let local = self
            .identity
            .ensure_public_key(crate::IdentityPurpose::Root)?;
        let new_group_id = GroupId::from_bytes(fixed(&own.new_group_id, Error::Serialization)?);
        let coordination_id = fixed(&own.coordination_id, Error::Serialization)?;
        material.verify_for(local, new_group_id, coordination_id)?;
        let is_spent = candidate
            .consumed_key_package_hashes
            .iter()
            .any(|hash| hash.as_slice() == material.package_hash());
        if material.member_identity() != sender || is_spent {
            return Err(Error::InvalidSignature);
        }
        answers.take(material)?;
        let own = &mut candidate.pending_group_upgrades[at];
        own.join_materials = answers.encode();
        Ok(())
    }

    fn stage_follow_upgrade(
        &self,
        command_id: &str,
        policy: &PigeonGroupPolicy,
        sender: SigningPublicKey,
        upgraded: &proto::GroupUpgraded,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let group_id = policy.group_id();
        let stored = stored_in(candidate, group_id.as_bytes())?;
        let by = MemberId::of(&sender);
        let followed = stored.upgrade.as_mut().filter(|known| {
            known.upgraded_by == by.as_bytes() && known.new_group_id == upgraded.new_group_id
        });
        let Some(followed) = followed else {
            return Ok(());
        };
        followed.is_done = true;
        followed.join_request.clear();
        close(candidate, group_id);
        if is_named(&upgraded.member_ids, &self.member_id()?) {
            let relay_url = Some(policy.relay_url());
            stage_fetch_welcome(
                command_id,
                &upgraded.notice,
                relay_url,
                &sender.to_vec(),
                candidate,
                output,
            )?;
        }
        Ok(())
    }

    /// The old group that `engine`'s group replaces, or empty. The device that made it
    /// adds this client. Its Welcome may be lost, so an admin of the old group can do
    /// that too. A Welcome shows by itself neither who made its group nor who is an
    /// admin there.
    pub(in crate::client::transaction) fn replaced_group(
        &self,
        candidate: &mut proto::ClientCheckpoint,
        engine: &GroupEngine,
        adder: MemberId,
    ) -> Result<Vec<u8>, Error> {
        let policy = engine.policy();
        let new_group_id = engine.group_id();
        let mut is_named = false;
        let local = self.member_id()?;
        for stored in &mut candidate.groups {
            let old = PigeonGroupPolicy::decode(&stored.policy)?;
            if !old.members().iter().any(|key| MemberId::of(key) == local) {
                continue;
            }
            let Some(known) = &mut stored.upgrade else {
                continue;
            };
            if known.new_group_id != new_group_id.as_bytes() {
                continue;
            }
            is_named = true;
            let is_founder = known.upgraded_by == MemberId::of(&policy.founder()).as_bytes();
            let may_add = known.upgraded_by == adder.as_bytes()
                || old
                    .admins()
                    .iter()
                    .any(|admin| MemberId::of(admin) == adder);
            let is_the_one =
                known.is_done && is_founder && may_add && policy.directory() == LINKED_DIRECTORY;
            if is_the_one || known.has_joined {
                known.has_joined = true;
                return Ok(stored.group_id.clone());
            }
        }
        if is_named {
            return Err(Error::InvalidSignature);
        }
        Ok(Vec::new())
    }
}

/// The members who were removed from their person, as the device `by` says in its
/// offer. Whoever gets the offer may not have heard of that.
fn removed_by(
    offer: &proto::GroupUpgradeOffer,
    by: &MemberId,
    policy: &PigeonGroupPolicy,
) -> Result<Vec<Vec<u8>>, Error> {
    if offer.linked_devices.is_empty() {
        return Ok(Vec::new());
    }
    let said = SpokenDevices::verify(&offer.linked_devices)?.word();
    if said.by != *by {
        return Err(Error::InvalidSignature);
    }
    let members = policy.members().iter().map(MemberId::of);
    Ok(members
        .filter(|member| said.devices.is_removed(member))
        .map(|member| member.as_bytes().to_vec())
        .collect())
}

pub(super) fn stored_in<'a>(
    candidate: &'a mut proto::ClientCheckpoint,
    group_id: &[u8],
) -> Result<&'a mut proto::StoredGroup, Error> {
    let mut groups = candidate.groups.iter_mut();
    groups
        .find(|stored| stored.group_id == group_id)
        .ok_or(Error::InvalidKey)
}

/// Ends what this client was still doing in a group that nobody writes to any more.
pub(super) fn close(candidate: &mut proto::ClientCheckpoint, group_id: GroupId) {
    let id = group_id.as_bytes().as_slice();
    candidate
        .pending_group_upgrades
        .retain(|own| own.group_id != id);
    candidate
        .pending_group_additions
        .retain(|kept| kept.group_id != id);
    candidate
        .pending_group_invitations
        .retain(|kept| kept.group_id != id);
    candidate
        .pending_group_leaves
        .retain(|kept| kept.group_id != id);
    candidate.group_invites.retain(|invite| {
        !GroupInviteTicket::decode(&invite.ticket).is_ok_and(|ticket| ticket.group_id() == group_id)
    });
}
