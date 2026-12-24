// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking a device list, and bringing the chats held in line with who the
//! person's devices are now. Every step compares states, so running one twice
//! or after a crash changes nothing more.

use super::sending::queue;
use super::{
    MAX_BLOCKED_PERSONS, contact_position, own_account, person_of, position, stored_name, write,
};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::retire_contact;
use crate::client::{AppEvent, ClientOutput};
use crate::directory::{
    AccountName, DirectoryError, HeldList, LinkError, ListedPerson, MAX_REMEMBERED_DEVICES, Person,
    PersonId,
};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto};

const ASK_AGAIN_AFTER_MS: i64 = 7 * 24 * 3600 * 1000;

pub(in crate::client::transaction) struct Notices<'a> {
    pub(in crate::client::transaction) command_id: &'a str,
    pub(in crate::client::transaction) events: &'a mut Vec<AppEvent>,
}

impl Notices<'_> {
    pub(super) fn push(&mut self, kind: &str, body: proto::app_event::Body) {
        self.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{}:{kind}:{}", self.command_id, self.events.len()),
                body: Some(body),
            },
        });
    }
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Takes a list the host fetched. Two lists with one version are reported
    /// as an event as well, so the host's user sees it whoever noticed.
    pub(super) fn stage_apply_device_list(
        &self,
        apply: &proto::ApplyDeviceList,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let list = self.pinned_directory()?.verify(&apply.signed_list)?;
        let account = list.list().account().clone();
        let version = list.list().version();
        let vouched = match apply.vouched_member_id.as_slice() {
            [] => None,
            member => Some(MemberId::from_bytes(member)?),
        };
        match self.stage_take_list(list, vouched, candidate, notices) {
            Err(Error::Directory(DirectoryError::Conflict { .. })) => {
                report_conflict(candidate, &account, version, None, notices);
                return Ok(());
            }
            taken => taken?,
        }
        let id = account.person_id();
        let at = position(candidate, &id).ok_or(Error::Serialization)?;
        candidate.persons[at].refreshed_at_ms = apply.now_ms;
        self.stage_ask_again(&id, apply.now_ms, candidate, output)?;
        self.stage_join_all(&id, candidate, notices)
    }

    /// Sends the KeyPackage again to each listed device that has not answered
    /// it for a week, or that reads another relay than when it was sent. A relay
    /// deletes one after 30 days, and what waits for the device would wait on.
    fn stage_ask_again(
        &self,
        id: &PersonId,
        now_ms: i64,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let person = self.person_in(candidate, id)?.ok_or(Error::Serialization)?;
        for device in person.effective_devices() {
            let card = person.list().and_then(|list| list.card_of(&device));
            let (Some(index), Some(card)) = (contact_position(candidate, &device), card) else {
                continue;
            };
            let contact = &mut candidate.pairwise_contacts[index];
            let is_unanswered =
                contact.group_id.is_empty() && !contact.pending_key_package_ref.is_empty();
            if contact.opened_for.is_empty() || !is_unanswered {
                continue;
            }
            let relay_url = card.relay_urls().first().cloned().unwrap_or_default();
            let has_moved = contact.relay_url != relay_url;
            let is_due = contact.asked_at_ms != 0
                && now_ms.saturating_sub(contact.asked_at_ms) >= ASK_AGAIN_AFTER_MS;
            contact.relay_url = relay_url;
            if contact.asked_at_ms == 0 || has_moved || is_due {
                contact.asked_at_ms = now_ms;
            }
            if has_moved || is_due {
                queue(output, self.stage_ask_for_chat(index, candidate)?);
            }
        }
        Ok(())
    }

    /// Stores `list` if it is newer than the one held, and follows it.
    pub(in crate::client::transaction) fn stage_take_list(
        &self,
        list: HeldList,
        vouched: Option<MemberId>,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let id = list.person_id();
        let held = self.person_in(candidate, &id)?;
        let (known, before) = known_before(&held, &list, candidate)?;
        let person = match held.and_then(Person::into_listed) {
            Some(mut person) => {
                let directory = self.pinned_directory()?;
                if !person.replace(list, directory)? {
                    return Ok(());
                }
                person
            }
            None => ListedPerson::first(list, known.into_iter().chain(vouched)),
        };
        let at = position(candidate, &id).unwrap_or_else(|| {
            candidate.persons.push(proto::StoredPerson::default());
            candidate.persons.len() - 1
        });
        write(&mut candidate.persons[at], &person);
        self.stage_follow_devices(&id, before, None, candidate, notices)
    }

    /// Drops the chats with devices the person does not have any more, and
    /// says what changed since `before`.
    pub(super) fn stage_follow_devices(
        &self,
        id: &PersonId,
        before: Vec<MemberId>,
        rejected: Option<MemberId>,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let (Some(person), Some(at)) = (self.person_in(candidate, id)?, position(candidate, id))
        else {
            return Ok(());
        };
        let account = person.account().ok_or(Error::Serialization)?.clone();
        let after = person.effective_devices();
        let is_own = own_account(candidate)?.as_ref() == Some(&account);
        let local = self.member_id()?;
        let is_known = is_own || candidate.persons[at].is_contact || !before.is_empty();

        let digest = account.digest();
        let gone = |contact: &proto::StoredPairwiseContact| -> Result<bool, Error> {
            Ok((contact.joined || !contact.opened_for.is_empty())
                && person_of(contact)? == Some(digest)
                && !after.contains(&MemberId::from_bytes(&contact.member_id)?))
        };
        while let Some(index) = first_where(&candidate.pairwise_contacts, gone)? {
            retire_contact(candidate, index)?;
        }

        let added = difference(&after, &before);
        let removed: Vec<_> = difference(&before, &after)
            .into_iter()
            .filter(|device| Some(*device) != rejected)
            .collect();
        let changed = !added.is_empty() || !removed.is_empty() || rejected.is_some();
        if !is_known || !changed || (is_own && before.is_empty()) {
            return Ok(());
        }
        let bytes = |members: &[MemberId]| members.iter().map(|m| m.as_bytes().to_vec()).collect();
        notices.push(
            "devices",
            proto::app_event::Body::PersonDevicesChanged(proto::PersonDevicesChanged {
                account: Some(account.to_proto()),
                added: bytes(&added),
                removed: bytes(&removed),
                rejected: rejected.iter().map(|m| m.as_bytes().to_vec()).collect(),
                all_replaced: !removed.is_empty() && removed.len() == before.len(),
                this_device_removed: is_own && removed.contains(&local),
            }),
        );
        Ok(())
    }

    /// The user says `device` is not theirs. Their other devices and their
    /// contacts hear it from the follow-up of this and later commands.
    pub(super) fn stage_reject_device(
        &self,
        device: MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let own = own_account(candidate)?.ok_or(DirectoryError::RejectionRefused)?;
        if own.is_linked() {
            return Err(LinkError::UseUnlink.into());
        }
        self.stage_rejection(
            &own.person_id(),
            device,
            self.member_id()?,
            candidate,
            notices,
        )
    }

    pub(super) fn stage_rejection(
        &self,
        id: &PersonId,
        device: MemberId,
        by: MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let mut person = self
            .person_in(candidate, id)?
            .ok_or(DirectoryError::RejectionRefused)?;
        let before = person.effective_devices();
        person.reject(device, by)?;
        let at = position(candidate, id).ok_or(Error::Serialization)?;
        let listed = person.into_listed().ok_or(Error::Serialization)?;
        write(&mut candidate.persons[at], &listed);
        if !before.contains(&device) {
            return Ok(());
        }
        self.stage_follow_devices(id, before, Some(device), candidate, notices)
    }

    /// A contact says a device of its own person is not theirs. It counts only
    /// from a device that speaks for them and is older than the one it rejects.
    pub(in crate::client::transaction) fn stage_peer_rejection(
        &self,
        contact: usize,
        device: MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let contact = &candidate.pairwise_contacts[contact];
        let by = MemberId::from_bytes(&contact.member_id)?;
        let Some(person) = person_of(contact)?.filter(|_| contact.joined) else {
            return Ok(());
        };
        match self.stage_rejection(&PersonId::Account(person), device, by, candidate, notices) {
            Err(Error::Directory(_)) => Ok(()),
            applied => applied,
        }
    }

    /// Makes the person a contact. Nothing is sent until the user writes.
    pub(super) fn stage_add_person(
        &self,
        add: &proto::AddPerson,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let id = person_id(&add.person_id)?;
        let at = position(candidate, &id).ok_or(DirectoryError::NoList)?;
        if blocked_person(candidate, &add.person_id).is_some() {
            return Err(DirectoryError::Blocked.into());
        }
        candidate.persons[at].is_contact = true;
        self.stage_join_all(&id, candidate, notices)
    }

    pub(super) fn stage_remove_person(
        &self,
        remove: &proto::RemovePerson,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let id = person_id(&remove.person_id)?;
        if own_account(candidate)?.is_some_and(|own| own.person_id() == id) {
            return Err(Error::InvalidKey);
        }
        if remove.block && blocked_person(candidate, &remove.person_id).is_none() {
            if candidate.blocked_persons.len() >= MAX_BLOCKED_PERSONS {
                return Err(Error::ResourceLimit("blocked contacts"));
            }
            candidate.blocked_persons.push(proto::BlockedPerson {
                person_id: remove.person_id.clone(),
                member_ids: Vec::new(),
            });
        }
        let theirs = |contact: &proto::StoredPairwiseContact| {
            Ok(person_of(contact)?.is_some_and(|person| person == remove.person_id.as_slice()))
        };
        while let Some(index) = first_where(&candidate.pairwise_contacts, theirs)? {
            drop_device(candidate, &remove.person_id, index)?;
        }
        if let Some(at) = position(candidate, &id) {
            candidate.persons[at].is_contact = false;
            if !candidate.persons[at].linked_devices.is_empty() {
                candidate.persons.remove(at);
            }
        }
        Ok(())
    }
}

pub(super) fn drop_device(
    candidate: &mut proto::ClientCheckpoint,
    person_id: &[u8],
    index: usize,
) -> Result<(), Error> {
    let member = candidate.pairwise_contacts[index].member_id.clone();
    if let Some(at) = blocked_person(candidate, person_id) {
        let members = &mut candidate.blocked_persons[at].member_ids;
        if members.len() >= MAX_REMEMBERED_DEVICES {
            members.remove(0);
        }
        members.push(member);
    }
    retire_contact(candidate, index)
}

pub(super) fn stage_unblock_person(
    candidate: &mut proto::ClientCheckpoint,
    unblock: &proto::UnblockPerson,
) {
    candidate
        .blocked_persons
        .retain(|blocked| blocked.person_id != unblock.person_id);
}

pub(in crate::client::transaction) fn blocked_person_of(
    candidate: &proto::ClientCheckpoint,
    member: MemberId,
) -> Option<usize> {
    candidate.blocked_persons.iter().position(|blocked| {
        blocked
            .member_ids
            .iter()
            .any(|device| device.as_slice() == member.as_bytes())
    })
}

pub(super) fn blocked_person(
    candidate: &proto::ClientCheckpoint,
    person_id: &[u8],
) -> Option<usize> {
    candidate
        .blocked_persons
        .iter()
        .position(|blocked| blocked.person_id == person_id)
}

/// Raises an event the first time two lists with `version` are seen for
/// `account`.
pub(in crate::client::transaction) fn report_conflict(
    candidate: &mut proto::ClientCheckpoint,
    account: &AccountName,
    version: u64,
    quoted_by: Option<MemberId>,
    notices: &mut Notices,
) {
    let Some(at) = position(candidate, &account.person_id()) else {
        return;
    };
    let stored = &mut candidate.persons[at];
    if stored.conflict_version == version {
        return;
    }
    stored.conflict_version = version;
    notices.push(
        "conflict",
        proto::app_event::Body::DirectoryConflict(proto::DirectoryConflict {
            account: Some(account.to_proto()),
            version,
            quoted_by: quoted_by.map_or_else(Vec::new, |member| member.as_bytes().to_vec()),
        }),
    );
}

pub(super) fn person_id(bytes: &[u8]) -> Result<PersonId, Error> {
    Ok(PersonId::Account(
        bytes.try_into().map_err(|_| Error::InvalidKey)?,
    ))
}

/// The person's devices before `list`: all this client knew, and those of them
/// that the user can have seen as the person's.
pub(super) fn known_before(
    held: &Option<Person>,
    list: &HeldList,
    candidate: &proto::ClientCheckpoint,
) -> Result<(Vec<MemberId>, Vec<MemberId>), Error> {
    if let Some(person) = held {
        let known = person.effective_devices();
        return Ok((known.clone(), known));
    }
    let known = known_devices(candidate, &list.list().account().digest())?;
    let before = known
        .iter()
        .filter(|device| list.lists(device))
        .copied()
        .collect();
    Ok((known, before))
}

/// The contacts who named the account before its list came, whom the user
/// already writes to. They are older than any device the list adds.
fn known_devices(
    candidate: &proto::ClientCheckpoint,
    person: &[u8; 32],
) -> Result<Vec<MemberId>, Error> {
    let mut known = Vec::new();
    for contact in &candidate.pairwise_contacts {
        if let Some(claimed) = &contact.claimed_account
            && contact.relationship == proto::PairwiseRelationship::Contact as i32
            && stored_name(claimed)?.digest() == *person
        {
            known.push(MemberId::from_bytes(&contact.member_id)?);
        }
    }
    Ok(known)
}

fn first_where(
    contacts: &[proto::StoredPairwiseContact],
    test: impl Fn(&proto::StoredPairwiseContact) -> Result<bool, Error>,
) -> Result<Option<usize>, Error> {
    for (index, contact) in contacts.iter().enumerate() {
        if test(contact)? {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

fn difference(of: &[MemberId], without: &[MemberId]) -> Vec<MemberId> {
    of.iter()
        .filter(|member| !without.contains(member))
        .copied()
        .collect()
}
