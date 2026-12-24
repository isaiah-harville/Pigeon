// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a version 6 group knows of a person from what their own devices signed
//! (ADR 0024). The group's order settles two devices that remove each other: the
//! first commit counts, and the other's word is refused from then on.

use std::collections::{BTreeMap, BTreeSet};

use super::super::PolicyError;
use super::{Followed, GroupPerson, GroupPersons, PersonDevices, ids_from_proto, ids_to_proto};
use crate::directory::{AccountName, DeviceGraph, PersonId, Word};
use crate::identity::MemberId;
use crate::wire::proto;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GroupLinked {
    graph: DeviceGraph<()>,
    /// Removed devices that a statement here once showed to be the person's. A
    /// removal alone does not show that, so it can't shut out a stranger.
    former: BTreeSet<MemberId>,
    /// Devices whose leaves are older than their link, and name nobody.
    moved: BTreeSet<MemberId>,
}

impl GroupLinked {
    pub(super) fn first(device: MemberId) -> Self {
        Self {
            graph: DeviceGraph::first(device),
            former: BTreeSet::new(),
            moved: BTreeSet::new(),
        }
    }

    fn heard(said: &Word) -> Self {
        let mut linked = Self::first(said.devices.first_device());
        linked.learn(said, said.devices.clone().heard_first());
        linked
    }

    fn take(&mut self, said: &Word) -> Result<(), PolicyError> {
        if !self.graph.takes_word_of(&said.by, &said.devices) {
            return Err(PolicyError::StaleDeviceList);
        }
        self.learn(said, self.graph.merged(&said.devices));
        Ok(())
    }

    fn learn(&mut self, said: &Word, next: DeviceGraph<()>) {
        self.former.extend(self.graph.shown_devices());
        self.former.extend(said.devices.shown_devices());
        self.former.retain(|device| next.is_removed(device));
        self.graph = next;
    }

    pub(super) fn account(&self) -> AccountName {
        AccountName::linked(&self.graph.first_device())
    }

    pub(super) fn current(&self) -> BTreeSet<MemberId> {
        self.graph.current()
    }

    pub(super) fn has_moved(&self, device: &MemberId) -> bool {
        self.moved.contains(device)
    }

    pub(super) fn is_valid(&self, devices: &BTreeSet<MemberId>) -> bool {
        self.graph.is_pruned()
            && devices.is_subset(&self.current())
            && self.moved.is_subset(devices)
            && self
                .former
                .iter()
                .all(|device| self.graph.is_removed(device))
    }

    pub(super) fn to_proto(&self) -> proto::GroupLinkedDevices {
        let (links, removed) = self.graph.to_proto();
        proto::GroupLinkedDevices {
            first_member_id: self.graph.first_device().as_bytes().to_vec(),
            links,
            removed,
            former_ids: ids_to_proto(&self.former),
            moved_ids: ids_to_proto(&self.moved),
        }
    }

    pub(super) fn from_proto(linked: &proto::GroupLinkedDevices) -> Result<Self, PolicyError> {
        let graph =
            DeviceGraph::from_proto(&linked.first_member_id, &linked.links, &linked.removed);
        Ok(Self {
            graph: graph.map_err(|_| PolicyError::Malformed)?,
            former: ids_from_proto(&linked.former_ids)?,
            moved: ids_from_proto(&linked.moved_ids)?,
        })
    }
}

impl GroupPersons {
    /// Whether `said` is about someone who is here, so that the group follows it
    /// and does not add them.
    pub(crate) fn has_person_of(&self, said: &Word) -> bool {
        self.persons.contains_key(&said.person_id())
            || self.is_alone(&said.devices.first_device())
            || self.is_alone(&said.by)
    }

    /// A person who is one device, and whom no statement here tells of others.
    fn is_alone(&self, device: &MemberId) -> bool {
        self.persons.contains_key(&PersonId::Device(*device))
    }

    /// Whether `id` is a linked person whose first device is here on its own.
    pub(crate) fn has_as_one_device(&self, id: &PersonId) -> bool {
        self.are_linked()
            && self.persons.keys().any(|here| match here {
                PersonId::Device(device) => PersonId::of_linked(device) == *id,
                PersonId::Account(_) => false,
            })
    }

    /// Whether a person here removed this device of theirs. Its key stays out,
    /// also as someone else's.
    pub(crate) fn is_former(&self, device: &MemberId) -> bool {
        self.persons.values().any(|person| match &person.known {
            PersonDevices::Linked(linked) => linked.former.contains(device),
            _ => false,
        })
    }

    /// The person `said` is about, who is not here, with those of `added` that
    /// are theirs.
    pub(super) fn new_linked(
        &self,
        said: &Word,
        added: &BTreeSet<MemberId>,
    ) -> Result<GroupPerson, PolicyError> {
        if self.has_person_of(said) {
            return Err(PolicyError::InvalidRoster);
        }
        let linked = GroupLinked::heard(said);
        Ok(GroupPerson {
            devices: linked.current().intersection(added).copied().collect(),
            known: PersonDevices::Linked(linked),
        })
    }

    /// Follows `said` for a person here, and adds the leaves `added`. The first
    /// device and the one that speaks come along if they were here on their own:
    /// the first is who the person is, and the other says itself where it belongs.
    pub(super) fn followed_linked(
        &self,
        said: &Word,
        added: &BTreeSet<MemberId>,
    ) -> Result<(Self, Followed), PolicyError> {
        let mut next = self.clone();
        let id = said.person_id();
        let first = said.devices.first_device();
        let (mut linked, mut devices) = match next.persons.remove(&id) {
            Some(GroupPerson {
                known: PersonDevices::Linked(linked),
                devices,
            }) => (linked, devices),
            Some(_) => return Err(PolicyError::InvalidRoster),
            None if self.is_alone(&first) => (GroupLinked::first(first), BTreeSet::new()),
            None if self.is_alone(&said.by) => (GroupLinked::heard(said), BTreeSet::new()),
            None => return Err(PolicyError::InvalidRoster),
        };
        linked.take(said)?;
        for device in BTreeSet::from([first, said.by]) {
            if next.persons.remove(&PersonId::Device(device)).is_some() {
                next.pass_roles(PersonId::Device(device), id);
                devices.insert(device);
                linked.moved.insert(device);
            }
        }
        let current = linked.current();
        let is_free = |device: &MemberId| {
            current.contains(device)
                && !devices.contains(device)
                && next.person_of(device).is_none()
                && !next.is_former(device)
        };
        if !added.iter().all(is_free) {
            return Err(PolicyError::InvalidRoster);
        }
        let removed = devices.difference(&current).copied().collect();
        devices.retain(|device| current.contains(device));
        linked.moved.retain(|device| devices.contains(device));
        devices.extend(added);
        let known = PersonDevices::Linked(linked);
        next.persons.insert(id, GroupPerson { known, devices });
        Ok((next, Followed { removed }))
    }

    fn pass_roles(&mut self, from: PersonId, to: PersonId) {
        if self.admins.remove(&from) {
            self.admins.insert(to);
        }
        if self.owner == from {
            self.owner = to;
        }
    }

    /// The persons here once every word in `said` that counts was followed.
    fn after(&self, said: &[Word]) -> Self {
        said.iter().fold(self.clone(), |known, said| {
            let followed = known.followed_linked(said, &BTreeSet::new());
            followed.map_or(known, |(next, _)| next)
        })
    }

    /// Whether each word in `said` counts, and after them no admin has a device.
    pub(crate) fn loses_admins_to(&self, said: &[Word]) -> bool {
        let after = self.after(said);
        let is_theirs = |said: &Word| after.is_admin(&said.person_id());
        said.iter().all(is_theirs)
            && after
                .iter()
                .filter(|(id, _)| after.is_admin(id))
                .all(|(_, person)| person.devices.is_empty())
    }

    /// What `said`, all of it about the person `id`, would change here.
    pub(crate) fn change_by(&self, id: &PersonId, said: &[Word]) -> LinkedChange {
        let after = self.after(said);
        let Some(PersonDevices::Linked(linked)) = after.persons.get(id).map(|person| &person.known)
        else {
            return LinkedChange::default();
        };
        let leaves = |of: &Self| {
            let devices = of
                .persons
                .values()
                .flat_map(|person| person.devices.clone());
            devices.collect::<BTreeSet<_>>()
        };
        let here = leaves(&after);
        let removals = match self.persons.get(id).map(|person| &person.known) {
            Some(PersonDevices::Linked(before)) => before.graph.removals(),
            _ => BTreeMap::new(),
        };
        let first = PersonId::Device(linked.graph.first_device());
        let has_moved = |id: &PersonId| *id != first && !after.persons.contains_key(id);
        LinkedChange {
            dropped: leaves(self).difference(&here).copied().collect(),
            missing: linked
                .current()
                .into_iter()
                .filter(|device| !here.contains(device) && !after.is_former(device))
                .collect(),
            is_behind: linked.graph.removals() != removals || self.persons.keys().any(has_moved),
        }
    }
}

/// How the group differs from what a person's own devices say.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LinkedChange {
    pub(crate) dropped: Vec<MemberId>,
    pub(crate) missing: Vec<MemberId>,
    /// A removal that the group does not know, or a device that is still in it on
    /// its own. Neither waits for a device to join.
    pub(crate) is_behind: bool,
}
