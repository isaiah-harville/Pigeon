// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A version 5 group whose admins have all lost their devices. The admin role
//! stays with the persons, so their next devices are admins again. Until one is
//! in, any member commits what an admin's device would have committed on request.

use std::collections::BTreeSet;

use super::person_transitions::PersonChange;
use super::{PigeonGroupPolicy, PolicyError};
use crate::directory::{GroupList, PersonId};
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

    /// Whether `lists` hold one newer list for each person with an admin device
    /// here, and none of them names any of those devices.
    pub(crate) fn loses_admins_to(&self, lists: &[GroupList]) -> bool {
        let Some(persons) = self.persons() else {
            return false;
        };
        let listed: BTreeSet<_> = lists.iter().map(|list| list.held().person_id()).collect();
        let is_newer = |list: &GroupList| {
            persons
                .get(&list.held().person_id())
                .and_then(|person| person.list_stamp())
                .is_some_and(|(version, _)| list.held().list().version() > version)
        };
        let is_dropped = |admin: &SigningPublicKey| {
            let id = MemberId::of(admin);
            !lists.iter().any(|list| list.held().lists(&id))
        };
        !self.admins.is_empty()
            && listed.len() == lists.len()
            && listed == self.admin_persons()
            && lists.iter().all(is_newer)
            && self.admins.iter().all(is_dropped)
    }

    /// Follows `lists` out of a group whose admin devices are all lost, to a
    /// mailbox that those devices have no part in.
    pub(super) fn drop_lost_admins(
        &mut self,
        actor: &SigningPublicKey,
        lists: &[GroupList],
        coordination_id: [u8; 32],
    ) -> Result<PersonChange, PolicyError> {
        if !self.loses_admins_to(lists) || coordination_id == self.coordination_id {
            return Err(PolicyError::Unauthorized);
        }
        let mut removed = Vec::new();
        for list in lists {
            removed.extend(self.sync_devices(list, &[])?.removed);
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
