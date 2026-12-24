// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Accounts, their device lists, and the devices they stand for (ADR 0018).

mod copies;
mod header;
mod history_notes;
mod linked;
mod linking;
mod lists;
mod sending;
mod telling;
mod waiting;

pub use copies::ItemCopy;
pub(super) use copies::is_copy_of;
pub(super) use header::{CopyFor, ReceivedHeader, address};
pub use linked::LinkNotesFrom;
pub(super) use lists::{Notices, blocked_person_of, report_conflict};
pub(super) use waiting::{MAX_WAITING, drop_unused};

use std::collections::{BTreeSet, HashSet};

use prost::Message;

use super::PigeonClient;
use crate::Error;
use crate::client::ClientOutput;
use crate::directory::{
    AccountName, DirectoryError, HeldList, LinkedDevices, ListedPerson, MAX_DEVICE_LIST_BYTES,
    MAX_REMEMBERED_DEVICES, Person, PersonId, PinnedDirectory, Seniority, SpokenDevices,
};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{MEMBER_ID_BYTES, proto};

const MAX_BLOCKED_PERSONS: usize = 1024;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Trusts `directory` to list devices until this client is dropped. Lists
    /// already held stay, also when their key is no longer pinned.
    pub fn pin_directory(&mut self, directory: PinnedDirectory) {
        self.directory = Some(directory);
    }

    /// The pinned directory, or an error that says to pin one.
    pub fn pinned_directory(&self) -> Result<&PinnedDirectory, Error> {
        Ok(self.directory.as_ref().ok_or(DirectoryError::NotPinned)?)
    }

    /// The account this device belongs to.
    pub fn own_account(&self) -> Result<Option<AccountName>, Error> {
        own_account(&self.state)
    }

    /// Someone whose device list this client holds, or a contact as a person
    /// of one device.
    pub fn person(&self, id: &PersonId) -> Result<Option<Person>, Error> {
        self.person_in(&self.state, id)
    }

    /// The account whose person speaks through the contact `device`: its list
    /// names the device, and the device named the account itself.
    pub fn account_of(&self, device: &MemberId) -> Result<Option<AccountName>, Error> {
        let Some(index) = contact_position(&self.state, device) else {
            return Ok(None);
        };
        self.state.pairwise_contacts[index]
            .claimed_account
            .as_ref()
            .filter(|_| self.state.pairwise_contacts[index].joined)
            .map(stored_name)
            .transpose()
    }

    pub(super) fn person_in(
        &self,
        state: &proto::ClientCheckpoint,
        id: &PersonId,
    ) -> Result<Option<Person>, Error> {
        match id {
            PersonId::Device(member) => Ok(state
                .pairwise_contacts
                .iter()
                .any(|contact| contact.member_id.as_slice() == member.as_bytes())
                .then(|| Person::device(*member))),
            PersonId::Account(_) => {
                let Some(at) = position(state, id) else {
                    return Ok(None);
                };
                let mut person = decode(&state.persons[at])?;
                person.claimed = self.claimed(state, person.list.list().account())?;
                Ok(Some(Person::listed(person)))
            }
        }
    }

    /// The devices that named `account` as theirs: contacts who said so in
    /// their chat, and this device if it is its own.
    fn claimed(
        &self,
        state: &proto::ClientCheckpoint,
        account: &AccountName,
    ) -> Result<BTreeSet<MemberId>, Error> {
        let name = Some(account.to_proto());
        let mut claimed = state
            .pairwise_contacts
            .iter()
            .filter(|contact| contact.claimed_account == name)
            .map(|contact| MemberId::from_bytes(&contact.member_id))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if state.own_account == name {
            claimed.insert(self.member_id()?);
        }
        Ok(claimed)
    }

    /// The other devices of this device's own person, oldest first.
    pub(super) fn own_devices(
        &self,
        state: &proto::ClientCheckpoint,
    ) -> Result<Vec<MemberId>, Error> {
        let Some(own) = own_account(state)? else {
            return Ok(Vec::new());
        };
        let local = self.member_id()?;
        let devices = self
            .person_in(state, &own.person_id())?
            .map(|person| person.effective_devices())
            .unwrap_or_default();
        if own.is_linked() && !devices.contains(&local) {
            return Ok(Vec::new());
        }
        Ok(devices
            .into_iter()
            .filter(|device| *device != local)
            .collect())
    }

    /// When the host last gave a list for the account, in Unix milliseconds. A
    /// list whose key is not pinned any more counts as never given, so a host
    /// replaces it before the next message.
    pub fn list_refreshed_at_ms(&self, account: &AccountName) -> Option<i64> {
        let stored = &self.state.persons[position(&self.state, &account.person_id())?];
        let list = decode(stored).ok()?.list;
        self.directory
            .as_ref()?
            .signer_of(&list)
            .map(|_| stored.refreshed_at_ms)
    }

    pub fn is_person_contact(&self, account: &AccountName) -> bool {
        position(&self.state, &account.person_id())
            .is_some_and(|at| self.state.persons[at].is_contact)
    }

    /// Whether the user's own device list names `member`. Its entries never
    /// raise an alert: it is the same person's screen.
    pub(super) fn is_own_device(
        &self,
        state: &proto::ClientCheckpoint,
        member: &[u8],
    ) -> Result<bool, Error> {
        Ok(self
            .own_devices(state)?
            .iter()
            .any(|device| device.as_bytes().as_slice() == member))
    }

    /// Runs one of the commands about persons. Returns whether it changed
    /// anything worth a checkpoint.
    pub(super) fn stage_person_command(
        &self,
        command_id: &str,
        body: &proto::client_command::Body,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        use proto::client_command::Body;
        let mut events = Vec::new();
        let mut notices = Notices {
            command_id,
            events: &mut events,
        };
        match body {
            Body::SetOwnAccount(set) => return self.stage_set_own_account(set, candidate),
            Body::ApplyDeviceList(apply) => {
                self.stage_apply_device_list(apply, candidate, output, &mut notices)?
            }
            Body::SendToPerson(send) => {
                self.stage_send_to_person(send, candidate, output, &mut notices)?
            }
            Body::AddPerson(add) => self.stage_add_person(add, candidate, &mut notices)?,
            Body::RemovePerson(remove) => self.stage_remove_person(remove, candidate)?,
            Body::UnblockPerson(unblock) => lists::stage_unblock_person(candidate, unblock),
            Body::RejectDevice(reject) => {
                let device = MemberId::from_bytes(&reject.member_id)?;
                self.stage_reject_device(device, candidate, &mut notices)?
            }
            Body::TellOwnDevices(tell) => {
                self.stage_tell_own_devices(tell, candidate, output, &mut notices)?
            }
            Body::TellLinkingDevice(tell) => {
                self.stage_tell_linking_device(tell, candidate, output)?
            }
            Body::ConsentToLink(consent) => {
                self.stage_consent_to_link(consent, candidate, output)?
            }
            Body::WithdrawLinkConsent(_) => candidate.link_consent_linked_by.clear(),
            Body::LinkDevice(link) => self.stage_link_device(link, candidate, &mut notices)?,
            Body::UnlinkDevice(unlink) => {
                self.stage_unlink_device(command_id, unlink, candidate, output, &mut notices)?
            }
            Body::SetLinkedCard(set) => {
                if !self.stage_set_linked_card(set, candidate, &mut notices)? {
                    return Ok(false);
                }
            }
            Body::TellDeviceOfHistory(tell) => {
                self.stage_tell_device_of_history(tell, candidate, output, &mut notices)?
            }
            Body::WithdrawHistoryNotes(withdraw) => {
                history_notes::stage_withdraw(withdraw, candidate)?
            }
            _ => return Err(Error::MalformedBundle),
        }
        output.events.append(&mut events);
        Ok(true)
    }

    /// What any command may have released: a list that waited for its sender
    /// to become a contact, and a person who became one. One contact whose list
    /// cannot be taken stops no other.
    pub(super) fn stage_settle_persons(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let command_id = format!("{command_id}:settled");
        let mut events = Vec::new();
        let unsettled: HashSet<_> = candidate
            .persons
            .iter()
            .filter(|person| !person.is_contact)
            .map(|person| person.person_id.as_slice())
            .collect();
        let mut waiting = Vec::new();
        for contact in &candidate.pairwise_contacts {
            let is_contact = contact.relationship == proto::PairwiseRelationship::Contact as i32;
            let may_settle = contact.joined
                && !unsettled.is_empty()
                && contact.claimed_account != candidate.own_account
                && person_of(contact)?.is_some_and(|person| unsettled.contains(person.as_slice()));
            if is_contact
                && (!contact.offered_list.is_empty()
                    || !contact.offered_linked_devices.is_empty()
                    || may_settle)
            {
                waiting.push(MemberId::from_bytes(&contact.member_id)?);
            }
        }
        for member in waiting {
            let mut next = (candidate.clone(), events.clone());
            let mut notices = Notices {
                command_id: &command_id,
                events: &mut next.1,
            };
            let settled = self
                .stage_take_offer(&member, &mut next.0, &mut notices)
                .and_then(|()| self.stage_take_offered_links(&member, &mut next.0, &mut notices))
                .and_then(|()| self.stage_join(&member, &mut next.0, &mut notices));
            if settled.is_ok() {
                (*candidate, events) = next;
            }
        }
        output.events.append(&mut events);
        Ok(())
    }

    /// Payloads whose device has room again, and news of a rejected device.
    pub(super) fn stage_tell_persons(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        self.stage_send_waiting(command_id, candidate, output)?;
        self.stage_tell_rejections(command_id, candidate, output)
    }

    /// Records this device's account. It is said once: contacts learned it, and
    /// another account needs another identity. Returns whether it is new.
    pub(super) fn stage_set_own_account(
        &self,
        set: &proto::SetOwnAccount,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        let account = AccountName::new(self.pinned_directory()?.name(), &set.account)?;
        match own_account(candidate)? {
            Some(current) if current == account => Ok(false),
            Some(_) => Err(DirectoryError::AccountAlreadySet.into()),
            None => {
                candidate.own_account = Some(account.to_proto());
                Ok(true)
            }
        }
    }
}

pub(super) fn own_account(state: &proto::ClientCheckpoint) -> Result<Option<AccountName>, Error> {
    state.own_account.as_ref().map(stored_name).transpose()
}

fn stored_name(name: &proto::AccountName) -> Result<AccountName, Error> {
    AccountName::from_proto(name).map_err(|_| Error::Serialization)
}

/// The account `contact` belongs to: the one it names itself, or else the
/// person whose list it was opened from.
pub(super) fn person_of(contact: &proto::StoredPairwiseContact) -> Result<Option<[u8; 32]>, Error> {
    if let Some(claimed) = &contact.claimed_account {
        return Ok(Some(stored_name(claimed)?.digest()));
    }
    match contact.opened_for.as_slice() {
        [] => Ok(None),
        id => Ok(Some(id.try_into().map_err(|_| Error::Serialization)?)),
    }
}

/// The person `contact` proved to be a device of, or nothing.
pub(super) fn proven_person(contact: &proto::StoredPairwiseContact) -> Result<Vec<u8>, Error> {
    Ok(person_of(contact)?
        .filter(|_| contact.joined)
        .map_or_else(Vec::new, |person| person.to_vec()))
}

/// Whether this client may open a chat with `device` of the person `id` on its
/// own: it has none, and the person is this user or someone they added.
pub(super) fn may_open_chat(
    state: &proto::ClientCheckpoint,
    id: &PersonId,
    device: &MemberId,
) -> Result<bool, Error> {
    let is_known = own_account(state)?.is_some_and(|own| own.person_id() == *id)
        || position(state, id).is_some_and(|at| state.persons[at].is_contact);
    Ok(is_known && contact_position(state, device).is_none())
}

/// The root key of `member`, if this client has an open chat with it.
pub(super) fn chat_identity(state: &proto::ClientCheckpoint, member: &MemberId) -> Option<Vec<u8>> {
    let contact = &state.pairwise_contacts[contact_position(state, member)?];
    (!contact.group_id.is_empty() && !contact.identity.is_empty()).then(|| contact.identity.clone())
}

pub(super) fn contact_position(
    state: &proto::ClientCheckpoint,
    member: &MemberId,
) -> Option<usize> {
    state
        .pairwise_contacts
        .iter()
        .position(|contact| contact.member_id.as_slice() == member.as_bytes())
}

fn position(state: &proto::ClientCheckpoint, id: &PersonId) -> Option<usize> {
    let PersonId::Account(id) = id else {
        return None;
    };
    state
        .persons
        .iter()
        .position(|person| person.person_id == id)
}

/// Writes what `person` became into `stored`, and leaves the rest of it.
fn write(stored: &mut proto::StoredPerson, person: &ListedPerson) {
    stored.person_id = person.list.list().account().digest().to_vec();
    stored.signed_list = person.list.signed().to_vec();
    if let Some(linked) = &person.linked {
        stored.linked_devices = linked.encode();
        stored.linked_version = person.list.list().version();
    }
    write_spoken(stored, person);
    stored.seen_offset = person.seniority.offset;
    stored.seen = person.seniority.seen_to_proto();
    stored.rejections = person.seniority.rejections_to_proto();
}

fn write_spoken(stored: &mut proto::StoredPerson, person: &ListedPerson) {
    if let Some(linked) = &person.linked {
        stored.spoken_devices = person
            .spoken
            .iter()
            .map(|spoken| spoken.to_stored(linked).encode_to_vec())
            .collect();
    }
}

fn decode(stored: &proto::StoredPerson) -> Result<ListedPerson, Error> {
    let linked = match stored.linked_devices.as_slice() {
        [] => None,
        encoded => Some(LinkedDevices::from_stored(encoded).map_err(|_| Error::Serialization)?),
    };
    let list = match &linked {
        Some(linked) => {
            let left_out = stored
                .left_out
                .iter()
                .map(|device| MemberId::from_bytes(device))
                .collect::<Result<_, _>>()?;
            linked.as_list(stored.linked_version, &left_out)
        }
        None => HeldList::from_stored(&stored.signed_list).map_err(|_| Error::Serialization)?,
    };
    let spoken = match &linked {
        Some(linked) => read_spoken(&stored.spoken_devices, linked)?,
        None => Vec::new(),
    };
    Ok(ListedPerson {
        list,
        seniority: Seniority::from_proto(&stored.seen, &stored.rejections, stored.seen_offset)
            .map_err(|_| Error::Serialization)?,
        claimed: BTreeSet::new(),
        linked,
        spoken,
    })
}

fn read_spoken(stored: &[Vec<u8>], linked: &LinkedDevices) -> Result<Vec<SpokenDevices>, Error> {
    let read = |encoded: &Vec<u8>| {
        let spoken = proto::SignedLinkedDevices::decode(encoded.as_slice())
            .map_err(|_| Error::Serialization)?;
        SpokenDevices::from_stored(&spoken, linked).map_err(|_| Error::Serialization)
    };
    stored.iter().map(read).collect()
}

pub(super) fn are_well_formed(state: &proto::ClientCheckpoint) -> bool {
    let claimed = state
        .pairwise_contacts
        .iter()
        .filter_map(|contact| contact.claimed_account.as_ref());
    let members_are_well_formed =
        |members: &[Vec<u8>]| members.iter().all(|member| member.len() == MEMBER_ID_BYTES);
    state.persons.iter().all(is_well_formed)
        && waiting::are_well_formed(state)
        && state.blocked_persons.len() <= MAX_BLOCKED_PERSONS
        && state.blocked_persons.iter().all(|blocked| {
            blocked.person_id.len() == 32
                && blocked.member_ids.len() <= MAX_REMEMBERED_DEVICES
                && members_are_well_formed(&blocked.member_ids)
        })
        && state.pairwise_contacts.iter().all(|contact| {
            matches!(contact.opened_for.len(), 0 | 32)
                && matches!(contact.told_own_list.len(), 0 | 32)
                && contact.offered_list.len() <= MAX_DEVICE_LIST_BYTES
                && contact.told_rejections.len() <= MAX_REMEMBERED_DEVICES
                && members_are_well_formed(&contact.told_rejections)
        })
        && claimed
            .chain(&state.own_account)
            .all(|account| AccountName::from_proto(account).is_ok())
}

fn is_well_formed(stored: &proto::StoredPerson) -> bool {
    stored.person_id.len() == 32
        && stored.signed_list.is_empty() != stored.linked_devices.is_empty()
        && stored.left_out.len() <= MAX_REMEMBERED_DEVICES
        && stored.signed_list.len() <= MAX_DEVICE_LIST_BYTES
        && stored.seen.len() <= MAX_REMEMBERED_DEVICES
        && stored
            .seen
            .iter()
            .all(|seen| seen.member_id.len() == MEMBER_ID_BYTES)
        && stored.rejections.len() <= MAX_REMEMBERED_DEVICES * MAX_REMEMBERED_DEVICES
        && stored.rejections.iter().all(|rejection| {
            rejection.member_id.len() == MEMBER_ID_BYTES
                && rejection.rejected_by.len() == MEMBER_ID_BYTES
        })
}
