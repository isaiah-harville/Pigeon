// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Whether a Welcome adds this client back to a group it knows.

use super::PigeonClient;
use super::persons::linked_person_with;
use crate::Error;
use crate::directory::PersonId;
use crate::group::{GroupEngine, PigeonGroupPolicy};
use crate::identity::{GroupInviteTicket, MemberId, SecureIdentity, SigningPublicKey};
use crate::storage::StateStore;
use crate::wire::proto;

/// Whether a Welcome adds this client back to a group it knows.
pub(super) enum Readmission {
    Allowed,
    Refused,
    /// It may, once this client holds newer lists or has read more of the
    /// group's order.
    Waits,
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Whether a Welcome into a group this client knows adds it back, rather
    /// than replaying an old one or passing a fork off as the group.
    ///
    /// The group must have the same owner and be past the last epoch this
    /// client saw, so nothing issued before a removal reopens the group. The
    /// adder must have been an admin then, or this user must have asked to join
    /// by link: a Welcome does not prove that later admins were promoted. This
    /// client may still think it is a member, when it was removed while
    /// offline.
    pub(super) fn readmits(
        &self,
        candidate: &proto::ClientCheckpoint,
        known: &proto::StoredGroup,
        rejoined: &GroupEngine,
        adder: MemberId,
        notified_by: &[u8],
    ) -> Result<Readmission, Error> {
        let last_seen = PigeonGroupPolicy::decode(&known.policy)?;
        let policy = rejoined.policy();
        let asked = candidate.group_invite_joins.iter().any(|join| {
            join.progress == proto::GroupInviteProgress::Approved as i32
                && GroupInviteTicket::decode(&join.ticket)
                    .is_ok_and(|ticket| ticket.group_id() == rejoined.group_id())
        });
        let is_admin = |admin: &SigningPublicKey| MemberId::of(admin) == adder;
        if last_seen.dissolved()
            || policy.founder() != last_seen.founder()
            || rejoined.epoch() <= known.epoch
        {
            return Ok(Readmission::Refused);
        }
        let owner = has_same_owner(candidate, &last_seen, policy)?;
        if !matches!(owner, Readmission::Allowed) {
            return Ok(owner);
        }
        if asked
            || last_seen.admins().iter().any(is_admin)
            || self.readmits_device(candidate, &last_seen, policy, adder, notified_by)?
        {
            return Ok(Readmission::Allowed);
        }
        self.readmits_without_admins(candidate, &last_seen, policy, adder)
    }

    /// The same when the group's admins have lost every device, and a member who
    /// is no admin added this one. This client must see for itself that the admin
    /// devices it knew were gone: from the group's order, or from the lists it
    /// holds. One that is listed again was gone if it was added after the list
    /// that the group followed. This device may be one of them.
    fn readmits_without_admins(
        &self,
        candidate: &proto::ClientCheckpoint,
        last_seen: &PigeonGroupPolicy,
        policy: &PigeonGroupPolicy,
        adder: MemberId,
    ) -> Result<Readmission, Error> {
        let is_adder = |member: &SigningPublicKey| MemberId::of(member) == adder;
        let Some(before) = last_seen.persons() else {
            return Ok(Readmission::Refused);
        };
        if policy.admins().iter().any(is_adder) {
            return Ok(Readmission::Refused);
        }
        let mut can_check = match self.knows_member(candidate, last_seen, policy, adder)? {
            Readmission::Refused => return Ok(Readmission::Refused),
            known => matches!(known, Readmission::Allowed),
        };
        for admin in last_seen.admins().iter().map(MemberId::of) {
            if before.are_linked() {
                can_check &= self.knows_removed(candidate, &admin)?;
                continue;
            }
            let Some(person) = before.person_of(&admin) else {
                return Ok(Readmission::Refused);
            };
            let followed = before.get(&person).and_then(|person| person.list_stamp());
            let Some((followed, _)) = followed else {
                return Ok(Readmission::Refused);
            };
            let held = self.vouched_list(candidate, &person)?;
            can_check &= held.is_some_and(|list| {
                let list = list.held().list();
                let listed = list.devices().iter().find(|one| one.member_id() == admin);
                list.version() > followed
                    && listed.is_none_or(|device| device.added_version > followed)
            });
        }
        Ok(if can_check {
            Readmission::Allowed
        } else {
            Readmission::Waits
        })
    }

    /// Whether this client knows that the linked person of `device` removed it.
    pub(super) fn knows_removed(
        &self,
        candidate: &proto::ClientCheckpoint,
        device: &MemberId,
    ) -> Result<bool, Error> {
        let mut formers = candidate.persons.iter().flat_map(|held| &held.former_ids);
        if formers.any(|former| former.as_slice() == device.as_bytes()) {
            return Ok(true);
        }
        let Some(id) = linked_person_with(candidate, device)? else {
            return Ok(false);
        };
        let person = self.person_in(candidate, &id)?;
        Ok(person
            .as_ref()
            .and_then(|person| person.linked())
            .is_some_and(|linked| linked.is_removed(device)))
    }

    /// Whether `adder` was in the group when this client last looked, or is on
    /// this client's own copy of the list of a person who was.
    fn knows_member(
        &self,
        candidate: &proto::ClientCheckpoint,
        last_seen: &PigeonGroupPolicy,
        policy: &PigeonGroupPolicy,
        adder: MemberId,
    ) -> Result<Readmission, Error> {
        let (Some(before), Some(after)) = (last_seen.persons(), policy.persons()) else {
            return Ok(Readmission::Refused);
        };
        if before.person_of(&adder).is_some() {
            return Ok(Readmission::Allowed);
        }
        let Some(person) = after
            .person_of(&adder)
            .filter(|id| before.get(id).is_some() || before.has_as_one_device(id))
        else {
            return Ok(Readmission::Refused);
        };
        let is_theirs = if after.are_linked() {
            let known = self.person_in(candidate, &person)?;
            known.is_some_and(|known| known.effective_devices().contains(&adder))
        } else {
            let held = self.vouched_list(candidate, &person)?;
            held.is_some_and(|list| list.held().lists(&adder))
        };
        Ok(if is_theirs {
            Readmission::Allowed
        } else {
            Readmission::Waits
        })
    }

    /// The same for a device listed again, whose person may have changed every
    /// device it knew. An adder this client holds in the device list of a
    /// person who was an admin counts as that admin. So does whoever another of
    /// the user's own devices in the group sent the notice for.
    fn readmits_device(
        &self,
        candidate: &proto::ClientCheckpoint,
        last_seen: &PigeonGroupPolicy,
        policy: &PigeonGroupPolicy,
        adder: MemberId,
        notified_by: &[u8],
    ) -> Result<bool, Error> {
        let (Some(before), Some(after)) = (last_seen.persons(), policy.persons()) else {
            return Ok(false);
        };
        let local = self.member_id()?;
        let is_own_device = self.own_devices(candidate)?.iter().any(|device| {
            device.as_bytes().as_slice() == notified_by
                && after.person_of(device).is_some()
                && after.person_of(device) == after.person_of(&local)
        });
        if is_own_device {
            return Ok(true);
        }
        for (id, _) in before.iter().filter(|(id, _)| before.is_admin(id)) {
            let id = match id {
                PersonId::Device(device) if before.are_linked() => {
                    linked_person_with(candidate, device)?.unwrap_or(*id)
                }
                _ => *id,
            };
            let known = self.person_in(candidate, &id)?;
            if known.is_some_and(|person| person.effective_devices().contains(&adder)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Whether the owner is who it was. An owner with one device may be a linked person
/// since: the first device names that person, and of another one this client has to
/// know it.
fn has_same_owner(
    candidate: &proto::ClientCheckpoint,
    last_seen: &PigeonGroupPolicy,
    policy: &PigeonGroupPolicy,
) -> Result<Readmission, Error> {
    if last_seen.has_same_owner(policy) {
        return Ok(Readmission::Allowed);
    }
    let (Some(before), Some(after)) = (last_seen.persons(), policy.persons()) else {
        return Ok(Readmission::Refused);
    };
    let PersonId::Device(owner) = before.owner() else {
        return Ok(Readmission::Refused);
    };
    if !before.are_linked() || !after.are_linked() {
        return Ok(Readmission::Refused);
    }
    if after.owner() == PersonId::of_linked(&owner) {
        return Ok(Readmission::Allowed);
    }
    Ok(match linked_person_with(candidate, &owner)? {
        Some(id) if id == after.owner() => Readmission::Allowed,
        Some(_) => Readmission::Refused,
        None => Readmission::Waits,
    })
}
