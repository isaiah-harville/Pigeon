// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What linked devices say about their person (ADR 0023), and telling the
//! user's contacts and other devices what this one knows of its own.

use std::collections::BTreeSet;

use prost::Message;

use super::header::agreed_to_join;
use super::lists::{Notices, blocked_person_of};
use super::sending::queue;
use super::{contact_position, decode, own_account, person_of, position, write};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::{is_blocked, retire_contact};
use crate::directory::{LinkError, LinkedDevices, ListedPerson, Person, PersonId};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{
    MAX_PENDING_EFFECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES, PAIRWISE_PAYLOAD_VERSION, proto,
};

const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;
const TELL_AGAIN_AFTER_MS: i64 = 24 * 3600 * 1000;
/// What a stranger may leave here before the user accepts them.
const MAX_STRANGERS_LINKS_BYTES: usize = 64 * 1024;

/// Whose notes about linking this client reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkNotesFrom {
    #[default]
    Nobody,
    /// This device shows a code, and does not know who will scan it.
    Anyone,
    Device(MemberId),
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Reads what linked devices say, until this client is dropped. A host calls
    /// this if it shows people with several devices. Without it a linked device is
    /// a contact of its own.
    pub fn read_linked_devices(&mut self) {
        self.reads_links = true;
    }

    /// Notes from any other device are dropped.
    pub fn read_link_notes(&mut self, from: LinkNotesFrom) {
        self.link_notes_from = from;
    }

    /// Contacts whose app never said that it reads linked devices. A removal
    /// may not reach them.
    pub fn contacts_not_reading_links(&self) -> Result<Vec<MemberId>, Error> {
        let own = own_account(&self.state)?.map(|own| own.to_proto());
        let contacts = self.state.pairwise_contacts.iter().filter(|contact| {
            contact.relationship == CONTACT
                && !contact.reads_linked_devices
                && (own.is_none() || contact.claimed_account != own)
        });
        contacts
            .map(|contact| MemberId::from_bytes(&contact.member_id))
            .collect()
    }

    /// The other half of the digest check: what this client holds about the
    /// contact's linked devices, for the contact to compare.
    pub(in crate::client::transaction) fn links_held(
        &self,
        candidate: &proto::ClientCheckpoint,
        index: usize,
    ) -> Result<Option<proto::LinkedDevicesHeld>, Error> {
        let contact = &candidate.pairwise_contacts[index];
        let has_directory = contact
            .claimed_account
            .as_ref()
            .map(super::stored_name)
            .transpose()?
            .is_some_and(|account| !account.is_linked());
        if !self.reads_links || has_directory {
            return Ok(None);
        }
        let held = person_of(contact)?
            .filter(|_| contact.joined)
            .and_then(|person| position(candidate, &PersonId::Account(person)))
            .map(|at| decode(&candidate.persons[at]))
            .transpose()?
            .and_then(|person| person.linked);
        Ok(Some(proto::LinkedDevicesHeld {
            digest: held.map_or_else(Vec::new, |linked| linked.digest().to_vec()),
        }))
    }

    /// Takes in what a contact holds about this user's devices. If a statement
    /// was lost, the next follow-up tells them again.
    pub(in crate::client::transaction) fn stage_compare_links(
        &self,
        index: usize,
        held: &proto::LinkedDevicesHeld,
        now_ms: i64,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let own = own_links(candidate)?.map(|linked| linked.digest().to_vec());
        let contact = &mut candidate.pairwise_contacts[index];
        let is_first = !std::mem::replace(&mut contact.reads_linked_devices, true);
        let is_due = is_first
            || now_ms.saturating_sub(contact.told_links_again_at_ms) >= TELL_AGAIN_AFTER_MS;
        if own.is_some_and(|own| own != held.digest) && is_due && !contact.told_own_list.is_empty()
        {
            contact.told_own_list.clear();
            contact.told_links_again_at_ms = now_ms;
        }
        Ok(())
    }

    /// Takes what `member` says about its person's devices, whatever this user's
    /// relationship with it is. Returns whether the sender may stay.
    pub(in crate::client::transaction) fn stage_hear_links(
        &self,
        member: &MemberId,
        said: &proto::LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<bool, Error> {
        if !self.reads_links {
            return Ok(true);
        }
        let said = LinkedDevices::verify(said)?;
        let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
        let account = said.account();
        if candidate.pairwise_contacts[index].claimed_account != Some(account.to_proto()) {
            return Err(LinkError::OtherPerson.into());
        }
        let own = own_account(candidate)?;
        if own.as_ref() == Some(&account) {
            self.stage_merge_links(member, said, candidate, notices)?;
            return Ok(true);
        }
        let local = self.member_id()?;
        let agreed = agreed_to_join(candidate, &account);
        if own.is_none() && agreed && said.current().contains(&local) {
            candidate.own_account = Some(account.to_proto());
            self.stage_merge_links(member, said, candidate, notices)?;
            return Ok(true);
        }
        let id = account.person_id();
        let is_known = position(candidate, &id).is_some_and(|at| candidate.persons[at].is_contact)
            || said.current().iter().any(|device| {
                contact_position(candidate, device)
                    .is_some_and(|at| candidate.pairwise_contacts[at].relationship == CONTACT)
            });
        if is_known {
            self.stage_merge_links(member, said, candidate, notices)?;
            return Ok(true);
        }
        let is_shut_out = |device: &MemberId| {
            is_blocked(candidate, *device) || blocked_person_of(candidate, *device).is_some()
        };
        if said.named().iter().any(is_shut_out) {
            retire_contact(candidate, index)?;
            return Ok(false);
        }
        let offered = said.encode();
        if !said.current().contains(member) {
            return Err(LinkError::NotCurrent.into());
        }
        if offered.len() <= MAX_STRANGERS_LINKS_BYTES {
            candidate.pairwise_contacts[index].offered_linked_devices = offered;
        }
        Ok(true)
    }

    /// Takes what `member` said before the user knew them.
    pub(super) fn stage_take_offered_links(
        &self,
        member: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
        let contact = &mut candidate.pairwise_contacts[index];
        let offered = std::mem::take(&mut contact.offered_linked_devices);
        if offered.is_empty() {
            return Ok(());
        }
        let said = LinkedDevices::from_stored(&offered).map_err(|_| Error::Serialization)?;
        match self.stage_merge_links(member, said, candidate, notices) {
            Err(Error::Directory(_)) => Ok(()),
            taken => taken,
        }
    }

    /// Merges what `by` said with what is held, if `by` may say so.
    fn stage_merge_links(
        &self,
        by: &MemberId,
        said: LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let held = self.links_of(candidate, &said.account().person_id())?;
        let next = match held {
            Some(held) if held.takes_word_of(by, &said) => held.merged(&said, by),
            None if said.current().contains(by) => said.heard_first(),
            _ => return Err(LinkError::NotCurrent.into()),
        };
        self.stage_store_links(next, candidate, notices)
    }

    /// Takes what another device of this user's knows about a contact. It may be
    /// behind, but it can bring no removed device back. When the contact's devices
    /// removed each other, what this device heard first stands.
    pub(in crate::client::transaction) fn stage_learn_links(
        &self,
        from: &MemberId,
        encoded: &[u8],
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let said = proto::LinkedDevices::decode(encoded).map_err(|_| Error::MalformedBundle)?;
        let said = LinkedDevices::verify(&said)?;
        let account = said.account();
        if !self.reads_links || own_account(candidate)?.as_ref() == Some(&account) {
            return Ok(());
        }
        if said.current().contains(&self.member_id()?) {
            return Ok(());
        }
        let next = match self.links_of(candidate, &account.person_id())? {
            Some(held) if held.agrees_with(&said) => held.merged(&said, from),
            Some(_) => return Ok(()),
            None => said.heard_first(),
        };
        self.stage_store_links(next, candidate, notices)
    }

    fn links_of(
        &self,
        candidate: &proto::ClientCheckpoint,
        id: &PersonId,
    ) -> Result<Option<LinkedDevices>, Error> {
        Ok(self
            .person_in(candidate, id)?
            .and_then(Person::into_listed)
            .and_then(|person| person.linked))
    }

    /// Stores what is known now, and brings the chats held in line with it.
    pub(super) fn stage_store_links(
        &self,
        next: LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let account = next.account();
        let id = account.person_id();
        let is_own = own_account(candidate)?.as_ref() == Some(&account);
        let local = self.member_id()?;
        if !is_own && next.current().contains(&local) {
            return Err(LinkError::OtherPerson.into());
        }
        let left_out = self.left_out(&next, &id, is_own, candidate)?;
        let held = self.person_in(candidate, &id)?;
        let at = position(candidate, &id);
        let version = at.map_or(0, |at| candidate.persons[at].linked_version) + 1;
        let list = next.as_list(version, &left_out);
        let (known, before) = super::lists::known_before(&held, &list, candidate)?;
        let was_own = is_own && before.contains(&local);
        let is_own_now = is_own && next.current().contains(&local);
        let linked_by = next.linked_by(&local);
        let person = match held.and_then(Person::into_listed) {
            Some(person)
                if person.linked.as_ref() == Some(&next) && person.list.has_same_devices(&list) =>
            {
                return Ok(());
            }
            Some(mut person) => {
                person.follow_links(next, list);
                person
            }
            None => {
                let older: Vec<_> = if is_own {
                    next.current()
                        .into_iter()
                        .filter(|device| *device != local)
                        .collect()
                } else {
                    known
                };
                let mut person = ListedPerson::first(list, older);
                person.linked = Some(next);
                person
            }
        };
        let at = at.unwrap_or_else(|| {
            candidate.persons.push(proto::StoredPerson::default());
            candidate.persons.len() - 1
        });
        write(&mut candidate.persons[at], &person);
        candidate.persons[at].left_out = left_out
            .iter()
            .map(|device| device.as_bytes().to_vec())
            .collect();
        self.stage_follow_devices(&id, before, None, candidate, notices)?;
        if is_own_now
            && !was_own
            && let Some(linked_by) = linked_by
        {
            notices.push(
                "linked",
                proto::app_event::Body::JoinedLinkedPerson(proto::JoinedLinkedPerson {
                    account: Some(account.to_proto()),
                    linked_by: linked_by.as_bytes().to_vec(),
                }),
            );
        }
        self.stage_join_all(&id, candidate, notices)
    }

    /// The devices this client does not count as the person's, whatever they
    /// say: blocked ones, and those of someone else it knows.
    fn left_out(
        &self,
        linked: &LinkedDevices,
        id: &PersonId,
        is_own: bool,
        candidate: &proto::ClientCheckpoint,
    ) -> Result<BTreeSet<MemberId>, Error> {
        let local = self.member_id()?;
        let mut left_out = BTreeSet::new();
        for device in linked.current() {
            let is_anothers = match contact_position(candidate, &device) {
                Some(at) => {
                    let contact = &candidate.pairwise_contacts[at];
                    contact.joined
                        && person_of(contact)?.is_some_and(|of| PersonId::Account(of) != *id)
                }
                None => !is_own && device == local,
            };
            if is_anothers
                || is_blocked(candidate, device)
                || blocked_person_of(candidate, device).is_some()
            {
                left_out.insert(device);
            }
        }
        Ok(left_out)
    }

    /// Tells each contact and own device what this one knows of its person's
    /// devices, as fast as the queue empties. A device that was removed tells
    /// too: it is true, and some may not have heard.
    pub(in crate::client::transaction) fn stage_tell_links(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(linked) = own_links(candidate)?.filter(|_| self.reads_links) else {
            return Ok(());
        };
        self.stage_meet_own_devices(&linked, candidate, output)?;
        let digest = linked.digest_with_cards();
        for index in 0..candidate.pairwise_contacts.len() {
            let contact = &candidate.pairwise_contacts[index];
            if contact.relationship != CONTACT
                || contact.group_id.is_empty()
                || contact.told_own_list == digest
            {
                continue;
            }
            if !has_room(candidate, output) {
                return Ok(());
            }
            self.stage_tell_links_to(index, command_id, &linked, candidate, output)?;
        }
        Ok(())
    }

    /// Opens a chat with each own device another one linked, so that every
    /// device can tell every other whom it removes.
    fn stage_meet_own_devices(
        &self,
        linked: &LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let own_relays = linked.relays_of(&self.member_id()?);
        for device in self.own_devices(candidate)? {
            if contact_position(candidate, &device).is_none() {
                let person = linked.account().digest();
                self.stage_open_for_group(person, &own_relays, &device, candidate, output)?;
            }
        }
        Ok(())
    }

    pub(super) fn stage_tell_links_to(
        &self,
        index: usize,
        command_id: &str,
        linked: &LinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let payload = pairwise_payload(proto::pairwise_payload::Body::LinkedDevices(
            linked.to_proto(),
        ));
        let id = format!("{command_id}:links:{index}");
        let items = self.stage_pairwise_payload(&id, index, payload, candidate)?;
        queue(output, items);
        candidate.pairwise_contacts[index].told_own_list = linked.digest_with_cards().to_vec();
        Ok(())
    }
}

/// Statements leave half of what all chats share to the user's messages.
fn has_room(candidate: &proto::ClientCheckpoint, output: &ClientOutput) -> bool {
    let staged = output.outbound.iter().map(|item| &item.inner);
    let (mut count, mut bytes) = (0, 0);
    for item in candidate.pending_outbound.iter().chain(staged) {
        count += 1;
        bytes += item.encoded_len();
    }
    count < MAX_PENDING_OUTBOUND_ENTRIES / 2 && bytes < MAX_PENDING_EFFECT_BYTES / 2
}

/// What this client knows of its own person's linked devices.
pub(super) fn own_links(
    candidate: &proto::ClientCheckpoint,
) -> Result<Option<LinkedDevices>, Error> {
    let Some(at) = own_account(candidate)?.and_then(|own| position(candidate, &own.person_id()))
    else {
        return Ok(None);
    };
    Ok(decode(&candidate.persons[at])?.linked)
}

pub(super) fn pairwise_payload(body: proto::pairwise_payload::Body) -> proto::PairwisePayload {
    proto::PairwisePayload {
        version: PAIRWISE_PAYLOAD_VERSION,
        accepts_sealed: true,
        body: Some(body),
        ..Default::default()
    }
}
