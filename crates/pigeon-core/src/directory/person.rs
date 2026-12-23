// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this client makes of an account's device lists.

use std::collections::{BTreeMap, BTreeSet};

use super::{AccountName, DirectoryError, HeldList, PersonId, PinnedDirectory};
use crate::identity::MemberId;

/// Devices of one account whose first sighting is kept, listed or not. A
/// directory that lists new keys without end cannot grow a person past it.
pub(crate) const MAX_REMEMBERED_DEVICES: usize = 32;

/// Before every list version, which start at 1.
const BEFORE_ANY_LIST: u64 = 0;

/// Someone this client knows, and their devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    id: PersonId,
    account: Option<AccountName>,
    devices: Devices,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Devices {
    /// A contact with no device list.
    One(MemberId),
    Listed(Box<ListedPerson>),
}

/// An account with a device list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListedPerson {
    pub(crate) list: HeldList,
    /// Per device, the list version this client first saw it in, or
    /// [`BEFORE_ANY_LIST`]. Lower is older.
    pub(crate) first_seen: BTreeMap<MemberId, u64>,
    /// Added to a list's versions to compare them with `first_seen`. It rises
    /// when the directory starts its versions over under a new key.
    pub(crate) seen_offset: u64,
    /// Who rejected each device.
    pub(crate) rejections: BTreeMap<MemberId, BTreeSet<MemberId>>,
    /// Devices that named this account as their own.
    pub(crate) claimed: BTreeSet<MemberId>,
}

impl Person {
    /// A contact without an account: one device.
    pub fn device(member: MemberId) -> Self {
        Self {
            id: PersonId::Device(member),
            account: None,
            devices: Devices::One(member),
        }
    }

    /// An account whose directory vouched for one member and sent no list.
    pub fn vouched(account: AccountName, member: MemberId) -> Self {
        Self {
            id: account.person_id(),
            account: Some(account),
            devices: Devices::One(member),
        }
    }

    pub(crate) fn listed(person: ListedPerson) -> Self {
        Self {
            id: person.list.person_id(),
            account: Some(person.list.list().account().clone()),
            devices: Devices::Listed(Box::new(person)),
        }
    }

    pub(crate) fn into_listed(self) -> Option<ListedPerson> {
        match self.devices {
            Devices::One(_) => None,
            Devices::Listed(person) => Some(*person),
        }
    }

    pub fn id(&self) -> PersonId {
        self.id
    }

    pub fn account(&self) -> Option<&AccountName> {
        self.account.as_ref()
    }

    /// The newest verified list, or `None` for a person who is one device.
    pub fn list(&self) -> Option<&HeldList> {
        match &self.devices {
            Devices::One(_) => None,
            Devices::Listed(person) => Some(&person.list),
        }
    }

    /// The devices that receive what is sent to this person, oldest first:
    /// those listed, less each one that an older device rejected, if that
    /// device is itself on this list. 1:1 chats and groups both ask here.
    ///
    /// It does not wait for a device to name the account, because group
    /// members must agree on the answer and each hears from other devices. A
    /// device refuses what is sent to it for an account not its own.
    pub fn effective_devices(&self) -> Vec<MemberId> {
        match &self.devices {
            Devices::One(member) => vec![*member],
            Devices::Listed(person) => person.effective_devices(),
        }
    }

    /// Whether what `device` sends counts as this person's: the directory
    /// lists it, it named the account itself, and no older device rejected it.
    pub fn speaks_through(&self, device: &MemberId) -> bool {
        match &self.devices {
            Devices::One(member) => member == device,
            Devices::Listed(person) => {
                person.claimed.contains(device) && person.effective_devices().contains(device)
            }
        }
    }

    /// Records that `by` said `device` is not theirs. It counts only from a
    /// device this person speaks through that this client saw before the one it
    /// rejects, so a device a hostile directory adds cannot reject the real
    /// ones. It stops counting while `by` is not on the list, so a lost phone
    /// cannot keep its owner's new one out for good.
    pub fn reject(&mut self, device: MemberId, by: MemberId) -> Result<(), DirectoryError> {
        let may_reject = self.speaks_through(&by);
        let Devices::Listed(person) = &mut self.devices else {
            return Err(DirectoryError::RejectionRefused);
        };
        if !may_reject || !person.is_older(&by, &device) {
            return Err(DirectoryError::RejectionRefused);
        }
        person.rejections.entry(device).or_default().insert(by);
        Ok(())
    }
}

impl ListedPerson {
    /// The first list this client holds for an account. With nothing earlier to
    /// go by, it takes the directory's word for which device is older, except
    /// that the members this client already knew as the account's are older
    /// than all.
    pub(crate) fn first(list: HeldList, known: impl IntoIterator<Item = MemberId>) -> Self {
        let mut first_seen: BTreeMap<_, _> = list
            .list()
            .devices()
            .iter()
            .map(|device| (device.member_id(), device.added_version))
            .collect();
        first_seen.extend(known.into_iter().map(|member| (member, BEFORE_ANY_LIST)));
        Self {
            list,
            first_seen,
            seen_offset: 0,
            rejections: BTreeMap::new(),
            claimed: BTreeSet::new(),
        }
    }

    /// Replaces the list with a newer one that `directory` verified. Returns
    /// whether anything changed: the list already held is not an error.
    ///
    /// The held version binds only while the key that signed it is pinned, as
    /// a TUF client drops metadata whose key was rotated out. Without that,
    /// whoever stole a key could sign a version nothing later can pass.
    pub(crate) fn replace(
        &mut self,
        next: HeldList,
        directory: &PinnedDirectory,
    ) -> Result<bool, DirectoryError> {
        let (signer, next_signer) = (directory.signer_of(&self.list), directory.signer_of(&next));
        if next.digest() == self.list.digest() {
            // The same list signed by the next key outlives the old one.
            let re_signed = next_signer > signer;
            if re_signed {
                self.list = next;
            }
            return Ok(re_signed);
        }
        if signer.is_none() {
            self.start_versions_over(next);
            return Ok(true);
        }
        let (held, offered) = (self.list.list().version(), next.list().version());
        if offered < held {
            return Err(DirectoryError::Older { held, offered });
        }
        if offered == held {
            return Err(DirectoryError::Conflict { version: held });
        }
        for device in next.list().devices() {
            // A new device said to be older than the list already held was
            // missing from that list, so it counts as the newest.
            let first_seen = if device.added_version > held {
                device.added_version
            } else {
                offered
            };
            self.first_seen
                .entry(device.member_id())
                .or_insert(first_seen.saturating_add(self.seen_offset));
        }
        self.list = next;
        self.forget_departed();
        Ok(true)
    }

    /// Takes the first list under a new key. Known devices keep their order,
    /// and every other device is newer than all of them.
    fn start_versions_over(&mut self, next: HeldList) {
        let ages: BTreeSet<_> = self.first_seen.values().copied().collect();
        for first_seen in self.first_seen.values_mut() {
            *first_seen = ages.range(..*first_seen).count() as u64;
        }
        self.seen_offset = ages.len() as u64;
        for device in next.list().devices() {
            self.first_seen
                .entry(device.member_id())
                .or_insert(self.seen_offset + device.added_version);
        }
        self.list = next;
        self.forget_departed();
    }

    fn effective_devices(&self) -> Vec<MemberId> {
        let mut listed: Vec<_> = self
            .list
            .list()
            .devices()
            .iter()
            .map(|device| device.member_id())
            .collect();
        listed.sort_by_key(|device| (self.first_seen.get(device), *device));
        let mut effective: Vec<MemberId> = Vec::with_capacity(listed.len());
        for device in listed {
            let rejected = self.rejections.get(&device).is_some_and(|rejecters| {
                effective
                    .iter()
                    .any(|by| rejecters.contains(by) && self.is_older(by, &device))
            });
            if !rejected {
                effective.push(device);
            }
        }
        effective
    }

    fn is_older(&self, device: &MemberId, than: &MemberId) -> bool {
        match (self.first_seen.get(device), self.first_seen.get(than)) {
            (Some(device), Some(than)) => device < than,
            _ => false,
        }
    }

    /// Forgets the newest devices that left once there are too many, so a
    /// device that comes back is still as old as it was.
    fn forget_departed(&mut self) {
        let listed: BTreeSet<_> = self
            .list
            .list()
            .devices()
            .iter()
            .map(|device| device.member_id())
            .collect();
        let mut departed: Vec<_> = self
            .first_seen
            .iter()
            .filter(|(device, _)| !listed.contains(device))
            .map(|(device, first_seen)| (*first_seen, *device))
            .collect();
        departed.sort_unstable();
        while self.first_seen.len() > MAX_REMEMBERED_DEVICES {
            let Some((_, device)) = departed.pop() else {
                return;
            };
            self.first_seen.remove(&device);
            self.rejections.remove(&device);
            self.rejections.retain(|_, rejecters| {
                rejecters.remove(&device);
                !rejecters.is_empty()
            });
        }
    }
}
