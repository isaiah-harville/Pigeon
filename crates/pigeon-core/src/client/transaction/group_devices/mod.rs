// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Keeping each person's devices in a version 5 or 6 group in step with their
//! device list, or with what their linked devices say. Any member may start it and
//! an admin's device commits it. Every step compares states, so one that is repeated
//! does nothing.

mod asking;
#[cfg(test)]
mod full_tests;
mod joining;
mod moving;
mod requests;
mod speaking;
mod sync;

pub(super) use moving::{
    are_well_formed, close_former_mailbox, follow_move, forget_former_mailboxes, submit_registered,
};

pub(super) use speaking::{plan_introduction, still_members};

use super::PigeonClient;
use crate::Error;
use crate::directory::{GroupList, PersonId};
use crate::group::PigeonGroupPolicy;
use crate::identity::{
    GroupJoinMaterial, IdentityPurpose, MemberId, SecureIdentity, SigningPublicKey,
};
use crate::storage::StateStore;
use crate::wire::{IDENTITY_KEY_BYTES, MAX_MLS_OBJECT_BYTES, MEMBER_ID_BYTES, proto};

/// How a person's leaves differ from the devices this client knows them by.
#[derive(Default)]
pub(super) struct DeviceWork {
    /// Leaves that the list names no more.
    dropped: Vec<MemberId>,
    /// Devices of theirs with no leaf, oldest first.
    missing: Vec<MemberId>,
    /// Leaves of this user's own person that this device says are not theirs.
    rejected: Vec<MemberId>,
    /// The group does not know of a removal, or that a device is this person's.
    is_behind: bool,
}

impl DeviceWork {
    fn is_done(&self) -> bool {
        !self.is_urgent() && self.missing.is_empty() && self.rejected.is_empty()
    }

    /// Whether the group should change before any device joins.
    fn is_urgent(&self) -> bool {
        self.is_behind || !self.dropped.is_empty()
    }
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Compares a person's leaves with what this client knows of their devices.
    /// Nothing is left to do when the group follows a newer one.
    fn device_work(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
    ) -> Result<DeviceWork, Error> {
        if policy.persons().is_some_and(|persons| persons.are_linked()) {
            return self.linked_work(state, policy, id);
        }
        let mut work = DeviceWork::default();
        let Some(person) = policy.persons().and_then(|persons| persons.get(id)) else {
            return Ok(work);
        };
        let (Some((version, digest)), Some(known)) =
            (person.list_stamp(), self.person_in(state, id)?)
        else {
            return Ok(work);
        };
        let Some(held) = known.list() else {
            return Ok(work);
        };
        let is_same = held.digest() == digest;
        if !is_same && held.list().version() <= version {
            let replaces = self
                .vouched_list(state, id)?
                .is_some_and(|list| person.is_replaced_by(&list));
            if !replaces {
                return Ok(work);
            }
        }
        let effective = known.effective_devices();
        let local = self.member_id()?;
        let is_own = person.devices().contains(&local);
        work.dropped = person
            .devices()
            .iter()
            .filter(|device| !held.lists(device))
            .copied()
            .collect();
        work.missing = effective
            .iter()
            .filter(|device| !person.devices().contains(device) && !person.has_rejected(device))
            .copied()
            .collect();
        work.rejected = person
            .devices()
            .iter()
            .filter(|device| {
                is_own
                    && held.lists(device)
                    && !effective.contains(device)
                    && person.is_older(&local, device)
            })
            .copied()
            .collect();
        Ok(work)
    }

    /// The list held for the person, if its key is still pinned.
    pub(super) fn vouched_list(
        &self,
        state: &proto::ClientCheckpoint,
        id: &PersonId,
    ) -> Result<Option<GroupList>, Error> {
        let (Some(directory), Some(person)) = (&self.directory, self.person_in(state, id)?) else {
            return Ok(None);
        };
        Ok(person
            .list()
            .and_then(|list| GroupList::vouched(directory, list)))
    }

    /// The person `member` is in the group as, once the device list held for
    /// them names every leaf they have. Until then an admin's word is all there
    /// is, so nothing is attributed to them. Nor is what a device sent that an
    /// older one of theirs rejected, while its leaf is still there.
    pub(super) fn confirmed_person(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        member: SigningPublicKey,
    ) -> Result<Option<PersonId>, Error> {
        let Some(id) = policy
            .person_of(member)
            .filter(|_| policy.persons().is_some())
        else {
            return Ok(None);
        };
        let device = MemberId::of(&member);
        let is_rejected = self
            .person_in(state, &id)?
            .is_some_and(|person| match person.linked() {
                Some(linked) => linked.is_removed(&device),
                None => !person.effective_devices().contains(&device),
            });
        Ok((!is_rejected && self.is_confirmed(state, policy, &id)?).then_some(id))
    }

    /// The person id events name for a message from `member`, or empty.
    pub(super) fn shown_person(
        &self,
        state: &proto::ClientCheckpoint,
        stored: &proto::StoredGroup,
        member: SigningPublicKey,
    ) -> Result<Vec<u8>, Error> {
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        Ok(self
            .confirmed_person(state, &policy, member)?
            .map_or_else(Vec::new, |person| person.to_bytes()))
    }

    fn is_confirmed(
        &self,
        state: &proto::ClientCheckpoint,
        policy: &PigeonGroupPolicy,
        id: &PersonId,
    ) -> Result<bool, Error> {
        let Some(person) = policy.persons().and_then(|persons| persons.get(id)) else {
            return Ok(false);
        };
        if let PersonId::Device(_) = id {
            return Ok(true);
        }
        let shown = state
            .groups
            .iter()
            .find(|stored| stored.group_id == policy.group_id().as_bytes())
            .map_or(&[][..], |stored| &stored.shown_member_ids);
        let is_shown = |device: &MemberId| {
            let id = device.as_bytes().as_slice();
            shown
                .binary_search_by(|shown| shown.as_slice().cmp(id))
                .is_ok()
        };
        if !shown.is_empty() && person.devices().iter().all(is_shown) {
            return Ok(true);
        }
        Ok(self.person_in(state, id)?.is_some_and(|known| {
            known
                .list()
                .is_some_and(|list| person.devices().iter().all(|device| list.lists(device)))
        }))
    }

    /// Who is in the group, for the host.
    pub(super) fn group_persons_snapshot(
        &self,
        stored: &proto::StoredGroup,
        policy: &PigeonGroupPolicy,
    ) -> Result<Vec<proto::GroupPersonState>, Error> {
        let Some(persons) = policy.persons() else {
            return Ok(Vec::new());
        };
        let local = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let can_act = self.can_change_devices(&self.state, stored, policy, local);
        persons
            .iter()
            .map(|(id, person)| {
                let meant = self.person_meant(&self.state, policy, *id)?;
                let work = self.device_work(&self.state, policy, &meant)?;
                let ids = |devices: &[MemberId]| {
                    let ids = devices.iter().map(|device| device.as_bytes().to_vec());
                    ids.collect::<Vec<_>>()
                };
                Ok(proto::GroupPersonState {
                    person_id: id.to_bytes(),
                    account: person.account().map(|account| account.to_proto()),
                    device_identities: policy
                        .members()
                        .iter()
                        .filter(|member| person.devices().contains(&MemberId::of(member)))
                        .map(|member| member.to_vec())
                        .collect(),
                    is_owner: persons.owner() == *id,
                    is_admin: persons.is_admin(id),
                    is_confirmed: self.is_confirmed(&self.state, policy, id)?,
                    missing_member_ids: ids(&work.missing),
                    leaving_member_ids: [ids(&work.dropped), ids(&work.rejected)].concat(),
                    needs_sync: can_act && self.has_step(&self.state, policy, &meant, &work, local),
                })
            })
            .collect()
    }
}

fn position(state: &proto::ClientCheckpoint, group_id: &[u8], person: &[u8]) -> Option<usize> {
    state
        .pending_group_devices
        .iter()
        .position(|pending| pending.group_id == group_id && pending.person_id == person)
}

/// What this client keeps about a person's devices in a group.
fn entry<'a>(
    state: &'a mut proto::ClientCheckpoint,
    group_id: &[u8],
    person: &[u8],
) -> &'a mut proto::PendingGroupDevices {
    let at = position(state, group_id, person).unwrap_or_else(|| {
        state
            .pending_group_devices
            .push(proto::PendingGroupDevices {
                group_id: group_id.to_vec(),
                person_id: person.to_vec(),
                ..Default::default()
            });
        state.pending_group_devices.len() - 1
    });
    &mut state.pending_group_devices[at]
}

/// The member who asked for each of `added`, or empty for one this client asked
/// for itself.
pub(super) fn requesters_of(
    state: &proto::ClientCheckpoint,
    group_id: &[u8],
    added: &[Vec<u8>],
    local: SigningPublicKey,
) -> Vec<Vec<u8>> {
    let requester = |identity: &Vec<u8>| {
        state
            .pending_group_devices
            .iter()
            .filter(|pending| pending.group_id == group_id)
            .flat_map(|pending| &pending.materials)
            .find(|material| {
                GroupJoinMaterial::decode(&material.join_material)
                    .is_ok_and(|decoded| decoded.member_identity().as_slice() == identity)
            })
            .map(|material| material.requester_identity.clone())
            .filter(|requester| requester.as_slice() != local.as_slice())
            .unwrap_or_default()
    };
    added.iter().map(requester).collect()
}

/// Forgets what a canonical change settled: devices that joined or left, and
/// persons who are gone.
pub(super) fn settle_group_devices(
    state: &mut proto::ClientCheckpoint,
    policy: &PigeonGroupPolicy,
) {
    let group_id = policy.group_id();
    let members: Vec<_> = policy
        .members()
        .iter()
        .map(|member| MemberId::of(member).as_bytes().to_vec())
        .collect();
    for pending in &mut state.pending_group_devices {
        if pending.group_id != group_id.as_bytes() {
            continue;
        }
        pending.materials.retain(|material| {
            GroupJoinMaterial::decode(&material.join_material)
                .is_ok_and(|material| !policy.members().contains(&material.member_identity()))
        });
        pending
            .asked
            .retain(|asked| !members.contains(&asked.member_id));
        pending
            .rejections
            .retain(|rejection| members.contains(&rejection.member_id));
        let person = PersonId::from_bytes(&pending.person_id).ok();
        let followed = person
            .and_then(|id| policy.persons()?.get(&id)?.list_stamp())
            .map(|(_, digest)| digest.to_vec());
        if let Some(persons) = policy.persons().filter(|persons| persons.are_linked()) {
            speaking::forget_followed(pending, persons);
        }
        pending.sent.retain(|sent| {
            if sent.member_id.is_empty() {
                followed.as_ref() != Some(&sent.list_digest)
            } else {
                members.contains(&sent.member_id) == sent.list_digest.is_empty()
            }
        });
    }
    state.pending_group_devices.retain(|pending| {
        pending.group_id != group_id.as_bytes()
            || !is_empty(pending)
                && !policy.dissolved()
                && PersonId::from_bytes(&pending.person_id).is_ok_and(|id| {
                    policy
                        .persons()
                        .is_some_and(|persons| persons.get(&id).is_some())
                        || !pending.spoken_devices.is_empty()
                        || policy
                            .persons()
                            .is_some_and(|persons| persons.has_as_one_device(&id))
                })
    });
}

fn is_empty(pending: &proto::PendingGroupDevices) -> bool {
    pending.materials.is_empty()
        && pending.asked.is_empty()
        && pending.sent.is_empty()
        && pending.told_not_added.is_empty()
        && pending.rejections.is_empty()
        && pending.spoken_devices.is_empty()
        && !pending.is_introduction_due
}

pub(super) fn is_well_formed(pending: &proto::PendingGroupDevices) -> bool {
    let devices = crate::directory::MAX_REMEMBERED_DEVICES;
    let is_member = |id: &Vec<u8>| id.len() == MEMBER_ID_BYTES;
    pending.group_id.len() == 32
        && pending.person_id.len() == 32
        && pending.materials.len() <= devices
        && pending.materials.iter().all(|material| {
            material.requester_identity.len() == IDENTITY_KEY_BYTES
                && material.join_material.len() <= MAX_MLS_OBJECT_BYTES
        })
        && pending.asked.len() <= devices
        && pending
            .asked
            .iter()
            .all(|asked| is_member(&asked.member_id))
        && pending.sent.len() <= devices
        && pending.sent.iter().all(|sent| {
            matches!(sent.list_digest.len(), 0 | 32)
                && (sent.member_id.is_empty() || is_member(&sent.member_id))
        })
        && pending.told_not_added.len() <= devices
        && pending.told_not_added.iter().all(is_member)
        && pending.rejections.len() <= devices
        && speaking::spoken_in(pending).is_ok()
}
