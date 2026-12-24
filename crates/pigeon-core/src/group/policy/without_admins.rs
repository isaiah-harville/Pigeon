// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A version 5 or 6 group whose admins have all lost their devices. The admin role
//! stays with the persons, so their next devices are admins again. Until one is
//! in, any member commits what an admin's device would have committed on request.

use std::collections::BTreeSet;

use super::person_transitions::PersonChange;
use super::{PigeonGroupPolicy, PolicyError};
use crate::directory::{DeviceEvidence, GroupList, PersonId, SpokenDevices};
use crate::identity::{MemberId, SigningPublicKey};

impl PigeonGroupPolicy {
    /// Whether no device in the group is an admin's.
    pub(crate) fn lacks_admins(&self) -> bool {
        self.persons.is_some() && self.admins.is_empty()
    }

    /// Whether `member` commits what others ask for: device changes, rejections,
    /// and leaving.
    pub(crate) fn commits_requests(&self, member: SigningPublicKey) -> bool {
        self.is_admin(member) || self.lacks_admins() && self.has_member(&member)
    }

    pub(super) fn require_commits_requests(
        &self,
        member: &SigningPublicKey,
    ) -> Result<(), PolicyError> {
        self.commits_requests(*member)
            .then_some(())
            .ok_or(PolicyError::Unauthorized)
    }

    /// Whether `adder` may have added `joiner` to the group as it is now: an
    /// admin, or while no admin had a device in it, any member. The joiner may
    /// be the first such device to come back.
    pub(crate) fn may_have_added(&self, adder: MemberId, joiner: SigningPublicKey) -> bool {
        let is_adder = |member: &SigningPublicKey| MemberId::of(member) == adder;
        if self.admins.iter().any(is_adder) {
            return true;
        }
        let person = self.person_of(joiner);
        self.persons.is_some()
            && self.members.iter().any(is_adder)
            && self
                .admins
                .iter()
                .all(|admin| self.person_of(*admin) == person)
    }

    /// The persons whose devices are the group's admin devices.
    pub(crate) fn admin_persons(&self) -> BTreeSet<PersonId> {
        self.admins
            .iter()
            .filter_map(|admin| self.person_of(*admin))
            .collect()
    }

    /// Whether `evidence` holds something newer for each person with an admin
    /// device here, and after it none of them has any of those devices.
    pub(crate) fn loses_admins_to(&self, evidence: &[DeviceEvidence]) -> bool {
        let Some(persons) = self.persons() else {
            return false;
        };
        let admins = self.admin_persons();
        let about: BTreeSet<_> = evidence.iter().map(DeviceEvidence::person_id).collect();
        if admins.is_empty() || about.len() != evidence.len() {
            return false;
        }
        if persons.are_linked() {
            let said: Vec<_> = evidence
                .iter()
                .filter_map(DeviceEvidence::as_said)
                .map(SpokenDevices::word)
                .collect();
            return said.len() == evidence.len() && persons.loses_admins_to(&said);
        }
        let lists: Vec<_> = evidence
            .iter()
            .filter_map(DeviceEvidence::as_list)
            .collect();
        about == admins && lists.len() == evidence.len() && self.is_named_by_none_of(&lists)
    }

    fn is_named_by_none_of(&self, lists: &[&GroupList]) -> bool {
        let is_newer = |list: &&GroupList| {
            self.persons()
                .and_then(|persons| persons.get(&list.held().person_id()))
                .and_then(|person| person.list_stamp())
                .is_some_and(|(version, _)| list.held().list().version() > version)
        };
        let is_dropped = |admin: &SigningPublicKey| {
            let id = MemberId::of(admin);
            !lists.iter().any(|list| list.held().lists(&id))
        };
        lists.iter().all(is_newer) && self.admins.iter().all(is_dropped)
    }

    /// Follows `evidence` out of a group whose admin devices are all lost, to a
    /// mailbox that those devices have no part in.
    pub(super) fn drop_lost_admins(
        &mut self,
        actor: &SigningPublicKey,
        evidence: &[DeviceEvidence],
        coordination_id: [u8; 32],
    ) -> Result<PersonChange, PolicyError> {
        if !self.loses_admins_to(evidence) || coordination_id == self.coordination_id {
            return Err(PolicyError::Unauthorized);
        }
        let mut removed = Vec::new();
        for evidence in evidence {
            removed.extend(self.sync_devices(evidence, &[])?.removed);
        }
        removed.sort_unstable();
        if !self.lacks_admins() || !self.has_member(actor) {
            return Err(PolicyError::Unauthorized);
        }
        self.coordination_id = coordination_id;
        Ok(PersonChange {
            removed,
            ..PersonChange::default()
        })
    }
}
