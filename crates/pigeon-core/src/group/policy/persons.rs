// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who the leaves of a policy version 5 or 6 group belong to (ADR 0018 and 0024).
//!
//! Roles belong to persons, and a person's leaves are devices of theirs. In
//! version 5 the account's signed device list names them, in version 6 the devices
//! vouch for each other. Every member works out the same persons from the evidence
//! each commit carries.

mod account;
mod linked;

use std::collections::{BTreeMap, BTreeSet};

use super::{LINKED_VERSION, PERSONS_VERSION, PolicyError};
use crate::Error;
use crate::directory::{
    AccountName, DeviceEvidence, DirectoryError, GroupList, LINKED_DIRECTORY, PersonId,
};
use crate::identity::MemberId;
use crate::wire::proto;
use account::GroupAccount;
use linked::GroupLinked;
pub(crate) use linked::LinkedChange;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupPersons {
    pub(super) directory: String,
    pub(super) owner: PersonId,
    pub(super) admins: BTreeSet<PersonId>,
    pub(super) persons: BTreeMap<PersonId, GroupPerson>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupPerson {
    known: PersonDevices,
    /// The devices with a leaf.
    devices: BTreeSet<MemberId>,
}

/// How the group knows which devices are a person's.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PersonDevices {
    /// One device, which nothing here says more of.
    Alone,
    Listed(GroupAccount),
    Linked(GroupLinked),
}

/// What following evidence of a person's devices does to a person's leaves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Followed {
    pub(crate) removed: BTreeSet<MemberId>,
}

impl GroupPersons {
    /// The persons of a group `owner` makes: `devices`, each under the account
    /// whose evidence names it, or on its own.
    pub(super) fn found(
        directory: &str,
        owner: MemberId,
        devices: &BTreeSet<MemberId>,
        evidence: &[DeviceEvidence],
    ) -> Result<Self, PolicyError> {
        let mut persons = Self {
            directory: directory.to_owned(),
            owner: PersonId::Device(owner),
            admins: BTreeSet::new(),
            persons: BTreeMap::new(),
        };
        persons.add(devices, evidence)?;
        persons.owner = persons
            .person_of(&owner)
            .ok_or(PolicyError::InvalidRoster)?;
        persons.admins.insert(persons.owner);
        Ok(persons)
    }

    /// Adds persons who are not in the group. Every device in `added` must be
    /// one its evidence still counts, and all evidence must be used.
    pub(super) fn add(
        &mut self,
        added: &BTreeSet<MemberId>,
        evidence: &[DeviceEvidence],
    ) -> Result<(), PolicyError> {
        if added
            .iter()
            .any(|device| self.is_former(device) || self.person_of(device).is_some())
        {
            return Err(PolicyError::InvalidRoster);
        }
        let mut alone = added.clone();
        for evidence in evidence {
            let person = match evidence {
                DeviceEvidence::Listed(list) => GroupPerson::listed(list, added),
                DeviceEvidence::Linked(said) => self.new_linked(&said.word(), added)?,
            };
            alone.retain(|device| !person.devices.contains(device));
            let is_empty = person.devices.is_empty();
            if is_empty || self.persons.insert(evidence.person_id(), person).is_some() {
                return Err(PolicyError::InvalidRoster);
            }
        }
        for device in alone {
            let person = GroupPerson {
                known: PersonDevices::Alone,
                devices: BTreeSet::from([device]),
            };
            self.persons.insert(PersonId::Device(device), person);
        }
        Ok(())
    }

    pub(crate) fn has_person_in(&self, evidence: &DeviceEvidence) -> bool {
        match evidence {
            DeviceEvidence::Listed(_) => self.persons.contains_key(&evidence.person_id()),
            DeviceEvidence::Linked(said) => self.has_person_of(&said.word()),
        }
    }

    /// Follows `evidence` for a person already here, and adds the leaves `added`.
    pub(super) fn follow(
        &mut self,
        evidence: &DeviceEvidence,
        added: &BTreeSet<MemberId>,
    ) -> Result<Followed, PolicyError> {
        let before = self.clone();
        let followed = match evidence {
            DeviceEvidence::Listed(list) => self.follow_list(list, added)?,
            DeviceEvidence::Linked(said) => {
                let (next, followed) = self.followed_linked(&said.word(), added)?;
                *self = next;
                followed
            }
        };
        if *self == before {
            return Err(PolicyError::NoChange);
        }
        Ok(followed)
    }

    fn follow_list(
        &mut self,
        list: &GroupList,
        added: &BTreeSet<MemberId>,
    ) -> Result<Followed, PolicyError> {
        let person = self
            .persons
            .get_mut(&list.held().person_id())
            .ok_or(PolicyError::InvalidRoster)?;
        let PersonDevices::Listed(account) = &mut person.known else {
            return Err(PolicyError::InvalidRoster);
        };
        account.take(list)?;
        let effective: BTreeSet<_> = account.effective().into_iter().collect();
        let removed = person.devices.difference(&effective).copied().collect();
        if !added.is_subset(&effective) || !added.is_disjoint(&person.devices) {
            return Err(PolicyError::InvalidRoster);
        }
        person.devices.retain(|device| effective.contains(device));
        person.devices.extend(added);
        Ok(Followed { removed })
    }

    /// Whether this client accepts `evidence` for a person here. Everyone works out
    /// the same change from a list; only this answer depends on what the host
    /// pinned. A list that starts the versions over must come from a key that
    /// replaces the one before. What a person's own devices say needs no host: each
    /// signature was checked when it was read.
    pub(crate) fn check_trust(&self, evidence: &DeviceEvidence) -> Result<(), Error> {
        let Some(list) = evidence.as_list() else {
            return Ok(());
        };
        let before = self
            .persons
            .get(&list.held().person_id())
            .and_then(GroupPerson::account_state);
        if !list.is_trusted() {
            return Err(DirectoryError::Untrusted.into());
        }
        before
            .is_none_or(|account| {
                account.signer == list.signer()
                    || list.held().list().version() > account.version
                    || list.replaces(&account.signer)
            })
            .then_some(())
            .ok_or(PolicyError::StaleDeviceList.into())
    }

    /// Whether `by` may say that `device` is not theirs: the same person's, and
    /// older. The device stays out while `by` is on the list.
    pub(super) fn reject(&mut self, device: MemberId, by: MemberId) -> Result<(), PolicyError> {
        let id = self.person_of(&by).ok_or(PolicyError::Unauthorized)?;
        let person = self
            .persons
            .get_mut(&id)
            .ok_or(PolicyError::InvalidRoster)?;
        let PersonDevices::Listed(account) = &mut person.known else {
            return Err(PolicyError::Unauthorized);
        };
        if !person.devices.contains(&device) || !account.seniority.is_older(&by, &device) {
            return Err(PolicyError::Unauthorized);
        }
        account.seniority.reject(device, by);
        person.devices.remove(&device);
        Ok(())
    }

    /// Removes a person and returns the leaves they had.
    pub(super) fn remove(&mut self, id: &PersonId) -> Result<BTreeSet<MemberId>, PolicyError> {
        if *id == self.owner {
            return Err(PolicyError::Unauthorized);
        }
        self.admins.remove(id);
        self.persons
            .remove(id)
            .map(|person| person.devices)
            .ok_or(PolicyError::InvalidRoster)
    }

    pub(crate) fn are_linked(&self) -> bool {
        self.directory == LINKED_DIRECTORY
    }

    pub(crate) fn directory(&self) -> &str {
        &self.directory
    }

    pub(super) fn policy_version(&self) -> u32 {
        if self.are_linked() {
            LINKED_VERSION
        } else {
            PERSONS_VERSION
        }
    }

    pub(crate) fn person_of(&self, device: &MemberId) -> Option<PersonId> {
        self.persons
            .iter()
            .find(|(_, person)| person.devices.contains(device))
            .map(|(id, _)| *id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&PersonId, &GroupPerson)> {
        self.persons.iter()
    }

    pub(crate) fn get(&self, id: &PersonId) -> Option<&GroupPerson> {
        self.persons.get(id)
    }

    pub(crate) fn owner(&self) -> PersonId {
        self.owner
    }

    pub(crate) fn is_admin(&self, id: &PersonId) -> bool {
        self.admins.contains(id)
    }

    pub(super) fn validate(&self) -> Result<(), PolicyError> {
        let mut seen = BTreeSet::new();
        let is_valid = self.admins.contains(&self.owner)
            && self.admins.iter().all(|id| self.persons.contains_key(id))
            && self.persons.iter().all(|(id, person)| {
                person.is_valid(id, &self.directory)
                    && person.devices.iter().all(|device| seen.insert(*device))
            });
        is_valid.then_some(()).ok_or(PolicyError::InvalidRoster)
    }

    pub(super) fn to_proto(&self) -> proto::GroupPersons {
        proto::GroupPersons {
            directory: self.directory.clone(),
            owner_person_id: self.owner.to_bytes(),
            admin_person_ids: self.admins.iter().map(PersonId::to_bytes).collect(),
            persons: self
                .persons
                .iter()
                .map(|(id, person)| proto::GroupPerson {
                    person_id: id.to_bytes(),
                    account: person.account_state().map(GroupAccount::to_proto),
                    device_ids: ids_to_proto(&person.devices),
                    linked_devices: person.linked().map(GroupLinked::to_proto),
                })
                .collect(),
        }
    }

    /// Skips what only linked people have in a group of any other directory. Older
    /// clients do too, so refusing it would part this one from them.
    pub(super) fn from_proto(encoded: &proto::GroupPersons) -> Result<Self, PolicyError> {
        let id = |bytes: &[u8]| PersonId::from_bytes(bytes).map_err(|_| PolicyError::Malformed);
        let mut persons = BTreeMap::new();
        for person in &encoded.persons {
            let linked = person.linked_devices.as_ref();
            let linked = linked.filter(|_| encoded.directory == LINKED_DIRECTORY);
            let known = match (&person.account, linked) {
                (None, None) => PersonDevices::Alone,
                (Some(account), None) => {
                    PersonDevices::Listed(GroupAccount::from_proto(&encoded.directory, account)?)
                }
                (None, Some(linked)) => PersonDevices::Linked(GroupLinked::from_proto(linked)?),
                (Some(_), Some(_)) => return Err(PolicyError::Malformed),
            };
            let devices = ids_from_proto(&person.device_ids)?;
            persons.insert(id(&person.person_id)?, GroupPerson { known, devices });
        }
        Ok(Self {
            directory: encoded.directory.clone(),
            owner: id(&encoded.owner_person_id)?,
            admins: encoded
                .admin_person_ids
                .iter()
                .map(|admin| id(admin))
                .collect::<Result<_, _>>()?,
            persons,
        })
    }
}

impl GroupPerson {
    fn listed(list: &GroupList, added: &BTreeSet<MemberId>) -> Self {
        let account = GroupAccount::first(list, added);
        let effective = account.effective().into_iter();
        Self {
            devices: effective.filter(|device| added.contains(device)).collect(),
            known: PersonDevices::Listed(account),
        }
    }

    pub(crate) fn devices(&self) -> &BTreeSet<MemberId> {
        &self.devices
    }

    fn account_state(&self) -> Option<&GroupAccount> {
        match &self.known {
            PersonDevices::Listed(account) => Some(account),
            _ => None,
        }
    }

    fn linked(&self) -> Option<&GroupLinked> {
        match &self.known {
            PersonDevices::Linked(linked) => Some(linked),
            _ => None,
        }
    }

    pub(crate) fn account(&self) -> Option<AccountName> {
        match &self.known {
            PersonDevices::Alone => None,
            PersonDevices::Listed(account) => Some(account.name.clone()),
            PersonDevices::Linked(linked) => Some(linked.account()),
        }
    }

    /// The version and digest of the list the group last followed.
    pub(crate) fn list_stamp(&self) -> Option<(u64, [u8; 32])> {
        self.account_state()
            .map(|account| (account.version, account.digest))
    }

    /// Whether an older device in the group said `device` is not theirs.
    pub(crate) fn has_rejected(&self, device: &MemberId) -> bool {
        self.account_state().is_some_and(|account| {
            account.listed.contains(device) && !account.effective().contains(device)
        })
    }

    /// Whether `list`, with a version that is not newer, starts the versions
    /// over under a key that replaces the one before.
    pub(crate) fn is_replaced_by(&self, list: &GroupList) -> bool {
        self.account_state().is_some_and(|account| {
            account.signer != list.signer() && list.replaces(&account.signer)
        })
    }

    pub(crate) fn is_older(&self, device: &MemberId, than: &MemberId) -> bool {
        self.account_state()
            .is_some_and(|account| account.seniority.is_older(device, than))
    }

    pub(crate) fn awaits_device(&self) -> bool {
        let known: BTreeSet<_> = match &self.known {
            PersonDevices::Alone => return false,
            PersonDevices::Listed(account) => account.effective().into_iter().collect(),
            PersonDevices::Linked(linked) => linked.current(),
        };
        !known.is_subset(&self.devices)
    }

    /// The linked person `device`, one of theirs, must name in its leaf, or `None`
    /// if its leaf must name nobody.
    pub(super) fn claim_of(&self, id: &PersonId, device: &MemberId) -> Option<[u8; 32]> {
        match id {
            PersonId::Account(_) if self.linked().is_some_and(|of| of.has_moved(device)) => None,
            PersonId::Account(digest) => Some(*digest),
            PersonId::Device(_) => None,
        }
    }

    fn is_valid(&self, id: &PersonId, directory: &str) -> bool {
        let is_linked = directory == LINKED_DIRECTORY;
        match (id, &self.known) {
            (PersonId::Device(device), PersonDevices::Alone) => {
                self.devices == BTreeSet::from([*device])
            }
            (PersonId::Account(_), PersonDevices::Listed(account)) => {
                !is_linked
                    && account.name.directory() == directory
                    && account.name.person_id() == *id
                    && self
                        .devices
                        .is_subset(&account.effective().into_iter().collect())
            }
            (PersonId::Account(_), PersonDevices::Linked(linked)) => {
                is_linked && linked.account().person_id() == *id && linked.is_valid(&self.devices)
            }
            _ => false,
        }
    }
}

fn ids_to_proto(ids: &BTreeSet<MemberId>) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.as_bytes().to_vec()).collect()
}

fn ids_from_proto(ids: &[Vec<u8>]) -> Result<BTreeSet<MemberId>, PolicyError> {
    ids.iter()
        .map(|id| MemberId::from_bytes(id).map_err(|_| PolicyError::Malformed))
        .collect()
}
