// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Accounts, their device lists, and the header that ties a device to its
//! account (ADR 0018).

use std::collections::{BTreeMap, BTreeSet};

use super::PigeonClient;
use crate::Error;
use crate::directory::{
    AccountName, DirectoryError, HeldList, ListedPerson, MAX_DEVICE_LIST_BYTES,
    MAX_REMEMBERED_DEVICES, Person, PersonId, PinnedDirectory,
};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{MAX_STABLE_ID_BYTES, MEMBER_ID_BYTES, proto};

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
        match id {
            PersonId::Device(member) => Ok(self
                .state
                .pairwise_contacts
                .iter()
                .any(|contact| contact.member_id.as_slice() == member.as_bytes())
                .then(|| Person::device(*member))),
            PersonId::Account(_) => {
                let Some(stored) = position(&self.state, id).map(|at| &self.state.persons[at])
                else {
                    return Ok(None);
                };
                let mut person = decode(stored)?;
                person.claimed = self.claimed(person.list.list().account())?;
                Ok(Some(Person::listed(person)))
            }
        }
    }

    /// The devices that named `account` as theirs: contacts who said so in
    /// their chat, and this device if it is its own.
    fn claimed(&self, account: &AccountName) -> Result<BTreeSet<MemberId>, Error> {
        let name = Some(account.to_proto());
        let mut claimed = self
            .state
            .pairwise_contacts
            .iter()
            .filter(|contact| contact.claimed_account == name)
            .map(|contact| MemberId::from_bytes(&contact.member_id))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if self.state.own_account == name {
            claimed.insert(self.member_id()?);
        }
        Ok(claimed)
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

    /// Verifies a device list and stores it if it is newer than the one held.
    /// It changes no contact, trust level, block, or chat. Returns whether it
    /// was new.
    pub(super) fn stage_apply_device_list(
        &self,
        apply: &proto::ApplyDeviceList,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<bool, Error> {
        let list = self.pinned_directory()?.verify(&apply.signed_list)?;
        let Some(at) = position(candidate, &list.person_id()) else {
            let vouched = match apply.vouched_member_id.as_slice() {
                [] => None,
                member => Some(MemberId::from_bytes(member)?),
            };
            candidate
                .persons
                .push(encode(&ListedPerson::first(list, vouched)));
            return Ok(true);
        };
        let mut person = decode(&candidate.persons[at])?;
        let changed = person.replace(list)?;
        if changed {
            candidate.persons[at] = encode(&person);
        }
        Ok(changed)
    }
}

/// The header for what this client sends the contact at `index`, or `None`
/// when the host has not said which account this device belongs to. The
/// recipient is the account the contact named itself, never one a list puts it
/// under, so a directory cannot make a device refuse its own messages.
pub(super) fn person_header(
    candidate: &proto::ClientCheckpoint,
    index: usize,
) -> Result<Option<proto::PersonHeader>, Error> {
    let Some(sender) = own_account(candidate)? else {
        return Ok(None);
    };
    let recipient = candidate.pairwise_contacts[index]
        .claimed_account
        .as_ref()
        .map(stored_name)
        .transpose()?;
    Ok(Some(proto::PersonHeader {
        sender_list: stamp(candidate, &sender)?,
        recipient_list: match &recipient {
            Some(recipient) => stamp(candidate, recipient)?,
            None => None,
        },
        sender: Some(sender.to_proto()),
        recipient: recipient.as_ref().map(AccountName::to_proto),
        conversation_id: String::new(),
    }))
}

/// Takes in the header of a payload that MLS authenticated as the contact's.
/// The account it names as its own is only the contact's claim until a list
/// agrees. A payload for an account that is not this device's is refused, so
/// someone who lists this device under their account gets nothing shown here.
pub(super) fn receive_person_header(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
    header: Option<&proto::PersonHeader>,
) -> Result<(), Error> {
    let Some(header) = header else {
        return Ok(());
    };
    let named = |name: &Option<proto::AccountName>| {
        name.as_ref()
            .map(AccountName::from_proto)
            .transpose()
            .map_err(|_| Error::MalformedBundle)
    };
    let (sender, recipient) = (named(&header.sender)?, named(&header.recipient)?);
    let stamps = [&header.sender_list, &header.recipient_list];
    if header.conversation_id.len() > MAX_STABLE_ID_BYTES
        || stamps
            .into_iter()
            .flatten()
            .any(|stamp| stamp.version == 0 || stamp.digest.len() != 32)
    {
        return Err(Error::MalformedBundle);
    }
    if let (Some(own), Some(recipient)) = (own_account(candidate)?, recipient)
        && own != recipient
    {
        return Err(Error::InvalidSignature);
    }
    if let Some(sender) = sender {
        candidate.pairwise_contacts[index].claimed_account = Some(sender.to_proto());
    }
    Ok(())
}

fn own_account(state: &proto::ClientCheckpoint) -> Result<Option<AccountName>, Error> {
    state.own_account.as_ref().map(stored_name).transpose()
}

fn stored_name(name: &proto::AccountName) -> Result<AccountName, Error> {
    AccountName::from_proto(name).map_err(|_| Error::Serialization)
}

fn stamp(
    state: &proto::ClientCheckpoint,
    account: &AccountName,
) -> Result<Option<proto::ListStamp>, Error> {
    position(state, &account.person_id())
        .map(|at| Ok(decode(&state.persons[at])?.list.stamp()))
        .transpose()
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

fn encode(person: &ListedPerson) -> proto::StoredPerson {
    proto::StoredPerson {
        person_id: person.list.list().account().digest().to_vec(),
        signed_list: person.list.signed().to_vec(),
        seen: person
            .first_seen
            .iter()
            .map(|(device, first_seen)| proto::SeenDevice {
                member_id: device.as_bytes().to_vec(),
                first_seen: *first_seen,
            })
            .collect(),
        rejections: person
            .rejections
            .iter()
            .flat_map(|(device, rejecters)| {
                rejecters.iter().map(|by| proto::DeviceRejection {
                    member_id: device.as_bytes().to_vec(),
                    rejected_by: by.as_bytes().to_vec(),
                })
            })
            .collect(),
    }
}

fn decode(stored: &proto::StoredPerson) -> Result<ListedPerson, Error> {
    let member = |bytes: &[u8]| MemberId::from_bytes(bytes).map_err(|_| Error::Serialization);
    let mut rejections: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for rejection in &stored.rejections {
        rejections
            .entry(member(&rejection.member_id)?)
            .or_default()
            .insert(member(&rejection.rejected_by)?);
    }
    Ok(ListedPerson {
        list: HeldList::from_stored(&stored.signed_list).map_err(|_| Error::Serialization)?,
        first_seen: stored
            .seen
            .iter()
            .map(|seen| Ok((member(&seen.member_id)?, seen.first_seen)))
            .collect::<Result<_, Error>>()?,
        rejections,
        claimed: BTreeSet::new(),
    })
}

pub(super) fn are_well_formed(state: &proto::ClientCheckpoint) -> bool {
    let claimed = state
        .pairwise_contacts
        .iter()
        .filter_map(|contact| contact.claimed_account.as_ref());
    state.persons.iter().all(is_well_formed)
        && claimed
            .chain(&state.own_account)
            .all(|account| AccountName::from_proto(account).is_ok())
}

fn is_well_formed(stored: &proto::StoredPerson) -> bool {
    stored.person_id.len() == 32
        && !stored.signed_list.is_empty()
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
