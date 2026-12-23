// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Who the leaves of a policy version 5 group belong to (ADR 0018).
//!
//! Roles belong to persons, and a person's leaves are devices of theirs that
//! the account's signed device list names. Every member works out the same
//! persons from the list each commit carries.

use std::collections::{BTreeMap, BTreeSet};

use super::PolicyError;
use crate::Error;
use crate::directory::{AccountName, DirectoryError, GroupList, PersonId, Seniority, SignerId};
use crate::identity::MemberId;
use crate::wire::{fixed, proto};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupPersons {
    pub(super) directory: String,
    pub(super) owner: PersonId,
    pub(super) admins: BTreeSet<PersonId>,
    pub(super) persons: BTreeMap<PersonId, GroupPerson>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupPerson {
    /// `None` for a device with no account.
    account: Option<GroupAccount>,
    /// The devices with a leaf.
    devices: BTreeSet<MemberId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupAccount {
    name: AccountName,
    version: u64,
    digest: [u8; 32],
    signer: SignerId,
    listed: BTreeSet<MemberId>,
    seniority: Seniority,
}

/// What following a device list does to a person's leaves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Followed {
    pub(crate) removed: BTreeSet<MemberId>,
}

impl GroupPersons {
    /// The persons of a group `owner` makes: `devices`, each under the account
    /// whose list in `lists` names it, or on its own.
    pub(super) fn found(
        directory: &str,
        owner: MemberId,
        devices: &BTreeSet<MemberId>,
        lists: &[GroupList],
    ) -> Result<Self, PolicyError> {
        let mut persons = Self {
            directory: directory.to_owned(),
            owner: PersonId::Device(owner),
            admins: BTreeSet::new(),
            persons: BTreeMap::new(),
        };
        persons.add(devices, lists)?;
        persons.owner = persons
            .person_of(&owner)
            .ok_or(PolicyError::InvalidRoster)?;
        persons.admins.insert(persons.owner);
        Ok(persons)
    }

    /// Adds persons who are not in the group. Every device in `added` must be
    /// one its account's list still counts, and every list must be used.
    pub(super) fn add(
        &mut self,
        added: &BTreeSet<MemberId>,
        lists: &[GroupList],
    ) -> Result<(), PolicyError> {
        let mut alone = added.clone();
        for list in lists {
            let account = GroupAccount::first(list, added);
            let devices: BTreeSet<_> = account
                .effective()
                .into_iter()
                .filter(|device| added.contains(device))
                .collect();
            alone.retain(|device| !devices.contains(device));
            let id = list.held().person_id();
            if devices.is_empty() || self.persons.contains_key(&id) {
                return Err(PolicyError::InvalidRoster);
            }
            let account = Some(account);
            self.persons.insert(id, GroupPerson { account, devices });
        }
        for device in alone {
            let person = GroupPerson {
                account: None,
                devices: BTreeSet::from([device]),
            };
            let id = PersonId::Device(device);
            if self.person_of(&device).is_some() || self.persons.insert(id, person).is_some() {
                return Err(PolicyError::InvalidRoster);
            }
        }
        Ok(())
    }

    /// Follows `list` for a person already here, and adds the leaves `added`.
    pub(super) fn follow(
        &mut self,
        list: &GroupList,
        added: &BTreeSet<MemberId>,
    ) -> Result<Followed, PolicyError> {
        let before = self.clone();
        let person = self
            .persons
            .get_mut(&list.held().person_id())
            .ok_or(PolicyError::InvalidRoster)?;
        let account = person.account.as_mut().ok_or(PolicyError::InvalidRoster)?;
        account.take(list)?;
        let effective: BTreeSet<_> = account.effective().into_iter().collect();
        let removed = person.devices.difference(&effective).copied().collect();
        if !added.is_subset(&effective) || !added.is_disjoint(&person.devices) {
            return Err(PolicyError::InvalidRoster);
        }
        person.devices.retain(|device| effective.contains(device));
        person.devices.extend(added);
        if *self == before {
            return Err(PolicyError::NoChange);
        }
        Ok(Followed { removed })
    }

    /// Whether this client accepts `list` for a person here. Everyone works out
    /// the same change from a list; only this answer depends on what the host
    /// pinned. A list that starts the versions over must come from a key that
    /// replaces the one before.
    pub(crate) fn check_trust(&self, list: &GroupList) -> Result<(), Error> {
        let before = self
            .persons
            .get(&list.held().person_id())
            .and_then(|person| person.account.as_ref());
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
        let account = person.account.as_mut().ok_or(PolicyError::Unauthorized)?;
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
                    account: person.account.as_ref().map(GroupAccount::to_proto),
                    device_ids: ids_to_proto(&person.devices),
                })
                .collect(),
        }
    }

    pub(super) fn from_proto(encoded: &proto::GroupPersons) -> Result<Self, PolicyError> {
        let id = |bytes: &[u8]| PersonId::from_bytes(bytes).map_err(|_| PolicyError::Malformed);
        let mut persons = BTreeMap::new();
        for person in &encoded.persons {
            let account = person
                .account
                .as_ref()
                .map(|account| GroupAccount::from_proto(&encoded.directory, account))
                .transpose()?;
            let devices = ids_from_proto(&person.device_ids)?;
            persons.insert(id(&person.person_id)?, GroupPerson { account, devices });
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
    pub(crate) fn devices(&self) -> &BTreeSet<MemberId> {
        &self.devices
    }

    pub(crate) fn account(&self) -> Option<&AccountName> {
        self.account.as_ref().map(|account| &account.name)
    }

    /// The version and digest of the list the group last followed.
    pub(crate) fn list_stamp(&self) -> Option<(u64, [u8; 32])> {
        self.account
            .as_ref()
            .map(|account| (account.version, account.digest))
    }

    #[cfg(test)]
    pub(super) fn missing(&self) -> Vec<MemberId> {
        self.account.as_ref().map_or_else(Vec::new, |account| {
            account
                .effective()
                .into_iter()
                .filter(|device| !self.devices.contains(device))
                .collect()
        })
    }

    /// Whether an older device in the group said `device` is not theirs.
    pub(crate) fn has_rejected(&self, device: &MemberId) -> bool {
        self.account.as_ref().is_some_and(|account| {
            account.listed.contains(device) && !account.effective().contains(device)
        })
    }

    /// Whether `list`, with a version that is not newer, starts the versions
    /// over under a key that replaces the one before.
    pub(crate) fn is_replaced_by(&self, list: &GroupList) -> bool {
        self.account.as_ref().is_some_and(|account| {
            account.signer != list.signer() && list.replaces(&account.signer)
        })
    }

    pub(crate) fn is_older(&self, device: &MemberId, than: &MemberId) -> bool {
        self.account
            .as_ref()
            .is_some_and(|account| account.seniority.is_older(device, than))
    }

    fn is_valid(&self, id: &PersonId, directory: &str) -> bool {
        match (id, &self.account) {
            (PersonId::Device(device), None) => self.devices == BTreeSet::from([*device]),
            (PersonId::Account(_), Some(account)) => {
                account.name.directory() == directory
                    && account.name.person_id() == *id
                    && self
                        .devices
                        .is_subset(&account.effective().into_iter().collect())
            }
            _ => false,
        }
    }
}

impl GroupAccount {
    /// The devices in `known` count as older than any other: whoever adds the
    /// person knows them as theirs, whatever the directory says of their age.
    fn first(list: &GroupList, known: &BTreeSet<MemberId>) -> Self {
        let devices = list.held().list();
        let known = known.iter().copied().filter(|id| list.held().lists(id));
        Self {
            name: devices.account().clone(),
            version: devices.version(),
            digest: list.held().digest(),
            signer: list.signer(),
            listed: listed(list),
            seniority: Seniority::first(devices, known),
        }
    }

    fn take(&mut self, list: &GroupList) -> Result<(), PolicyError> {
        let next = list.held().list();
        let is_same = list.held().digest() == self.digest;
        match (is_same, list.signer() == self.signer) {
            (true, _) => {
                self.signer = list.signer();
                return Ok(());
            }
            _ if next.version() > self.version => self.seniority.take(next, self.version),
            (false, false) => self.seniority.start_versions_over(next),
            _ => return Err(PolicyError::StaleDeviceList),
        }
        self.version = next.version();
        self.digest = list.held().digest();
        self.signer = list.signer();
        self.listed = listed(list);
        Ok(())
    }

    fn effective(&self) -> Vec<MemberId> {
        self.seniority.effective(self.listed.iter().copied())
    }

    fn to_proto(&self) -> proto::GroupAccount {
        proto::GroupAccount {
            account: self.name.account().to_owned(),
            list_version: self.version,
            list_digest: self.digest.to_vec(),
            signer_id: self.signer.to_vec(),
            listed_ids: ids_to_proto(&self.listed),
            seen_offset: self.seniority.offset,
            seen: self.seniority.seen_to_proto(),
            rejections: self.seniority.rejections_to_proto(),
        }
    }

    fn from_proto(directory: &str, account: &proto::GroupAccount) -> Result<Self, PolicyError> {
        Ok(Self {
            name: AccountName::new(directory, &account.account)
                .map_err(|_| PolicyError::Malformed)?,
            version: account.list_version,
            digest: fixed(&account.list_digest, PolicyError::Malformed)?,
            signer: fixed(&account.signer_id, PolicyError::Malformed)?,
            listed: ids_from_proto(&account.listed_ids)?,
            seniority: Seniority::from_proto(
                &account.seen,
                &account.rejections,
                account.seen_offset,
            )
            .map_err(|_| PolicyError::Malformed)?,
        })
    }
}

fn listed(list: &GroupList) -> BTreeSet<MemberId> {
    let devices = list.held().list().devices().iter();
    devices.map(|device| device.member_id()).collect()
}

fn ids_to_proto(ids: &BTreeSet<MemberId>) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.as_bytes().to_vec()).collect()
}

fn ids_from_proto(ids: &[Vec<u8>]) -> Result<BTreeSet<MemberId>, PolicyError> {
    ids.iter()
        .map(|id| MemberId::from_bytes(id).map_err(|_| PolicyError::Malformed))
        .collect()
}
