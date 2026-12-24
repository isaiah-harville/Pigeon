// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this client makes of an account's device lists.

use std::collections::BTreeSet;

use super::linked::SpokenDevices;
use super::seniority::Seniority;
use super::{AccountName, DirectoryError, HeldList, LinkedDevices, PersonId, PinnedDirectory};
use crate::identity::MemberId;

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
    pub(crate) seniority: Seniority,
    /// Devices that named this account as their own.
    pub(crate) claimed: BTreeSet<MemberId>,
    /// What the devices said, if no directory lists them.
    pub(crate) linked: Option<LinkedDevices>,
    /// Which of them said what, for others to check.
    pub(crate) spoken: Vec<SpokenDevices>,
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

    /// Whether no directory lists this person's devices, and they vouch for each
    /// other.
    pub fn is_linked(&self) -> bool {
        self.account.as_ref().is_some_and(AccountName::is_linked)
    }

    pub(crate) fn linked(&self) -> Option<&LinkedDevices> {
        match &self.devices {
            Devices::One(_) => None,
            Devices::Listed(person) => person.linked.as_ref(),
        }
    }

    pub(crate) fn spoken(&self) -> &[SpokenDevices] {
        match &self.devices {
            Devices::One(_) => &[],
            Devices::Listed(person) => &person.spoken,
        }
    }

    /// Which device linked `device`, or `None` for the first one and for a
    /// person whom a directory lists.
    pub fn linked_by(&self, device: &MemberId) -> Option<MemberId> {
        self.linked()?.linked_by(device)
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

    /// Whether this client saw `device` on the person's list before `than`. Two
    /// that came together are of one age, and neither is older.
    pub fn is_older(&self, device: &MemberId, than: &MemberId) -> bool {
        match &self.devices {
            Devices::One(_) => false,
            Devices::Listed(person) => person.seniority.is_older(device, than),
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
        if person.linked.is_some() || !may_reject || !person.seniority.is_older(&by, &device) {
            return Err(DirectoryError::RejectionRefused);
        }
        person.seniority.reject(device, by);
        Ok(())
    }
}

impl ListedPerson {
    /// The first list this client holds for an account. With nothing earlier to
    /// go by, it takes the directory's word for which device is older, except
    /// that the members this client already knew as the account's are older
    /// than all.
    pub(crate) fn first(list: HeldList, known: impl IntoIterator<Item = MemberId>) -> Self {
        Self {
            seniority: Seniority::first(list.list(), known),
            list,
            claimed: BTreeSet::new(),
            linked: None,
            spoken: Vec::new(),
        }
    }

    /// Takes what is now known of linked devices, as `list` has it.
    pub(crate) fn follow_links(&mut self, linked: LinkedDevices, list: HeldList) {
        self.seniority.take(list.list(), self.list.list().version());
        self.list = list;
        self.linked = Some(linked);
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
            let re_signed = next_signer > signer;
            if re_signed {
                self.list = next;
            }
            return Ok(re_signed);
        }
        if signer.is_none() {
            self.seniority.start_versions_over(next.list());
            self.list = next;
            return Ok(true);
        }
        let (held, offered) = (self.list.list().version(), next.list().version());
        if offered < held {
            return Err(DirectoryError::Older { held, offered });
        }
        if offered == held {
            return Err(DirectoryError::Conflict { version: held });
        }
        self.seniority.take(next.list(), held);
        self.list = next;
        Ok(true)
    }

    fn effective_devices(&self) -> Vec<MemberId> {
        let listed = self.list.list().devices().iter();
        self.seniority
            .effective(listed.map(|device| device.member_id()))
    }
}
