// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What linked devices say about their person (ADR 0023), and telling the
//! user's contacts and other devices what this one knows of its own.

use std::collections::BTreeSet;

use prost::Message;

use super::header::agreed_to_join;
use super::lists::{Notices, blocked_person_of};
use super::{contact_position, decode, own_account, person_of, position, write, write_spoken};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::{is_blocked, retire_contact};
use crate::directory::{
    LinkError, LinkedDevices, ListedPerson, Person, PersonId, SpokenDevices, remember_spoken,
};
use crate::identity::{MemberId, SecureIdentity, SigningPublicKey};
use crate::storage::StateStore;
use crate::wire::{PAIRWISE_PAYLOAD_VERSION, proto};

const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;
const TELL_AGAIN_AFTER_MS: i64 = 24 * 3600 * 1000;
/// What a stranger may leave here before the user accepts them.
const MAX_STRANGERS_LINKS_BYTES: usize = 64 * 1024;
pub(super) const MAX_DEVICE_WORDS: usize = 32;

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
        self.forget_snapshot();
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
        said: &proto::SignedLinkedDevices,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<bool, Error> {
        if !self.reads_links {
            return Ok(true);
        }
        let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
        let key = SigningPublicKey::from_bytes(&candidate.pairwise_contacts[index].identity)?;
        let offered = said.encode_to_vec();
        let said = Heard::verify(said, *member, &key)?;
        let account = said.devices.account();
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
        if own.is_none() && agreed && said.devices.current().contains(&local) {
            candidate.own_account = Some(account.to_proto());
            self.stage_merge_links(member, said, candidate, notices)?;
            return Ok(true);
        }
        let id = account.person_id();
        let is_known = position(candidate, &id).is_some_and(|at| candidate.persons[at].is_contact)
            || said.devices.current().iter().any(|device| {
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
        if said.devices.named().iter().any(is_shut_out) {
            retire_contact(candidate, index)?;
            return Ok(false);
        }
        if !said.devices.current().contains(member) {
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
        let key = SigningPublicKey::from_bytes(&contact.identity)?;
        let said = proto::SignedLinkedDevices::decode(offered.as_slice())
            .map_err(|_| Error::Serialization)?;
        let said = Heard::verify(&said, *member, &key).map_err(|_| Error::Serialization)?;
        match self.stage_merge_links(member, said, candidate, notices) {
            Err(Error::Directory(_)) => Ok(()),
            taken => taken,
        }
    }

    /// Merges what `by` said with what is held, if `by` may say so.
    fn stage_merge_links(
        &self,
        by: &MemberId,
        said: Heard,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let Heard {
            devices: said,
            spoken,
        } = said;
        let held = self.links_of(candidate, &said.account().person_id())?;
        let next = match held {
            Some(held) if held.takes_word_of(by, &said) => held.merged(&said, by),
            None if said.current().contains(by) => said.heard_first(),
            _ => return Err(LinkError::NotCurrent.into()),
        };
        let is_own = own_account(candidate)?.as_ref() == Some(&next.account());
        let word = spoken
            .as_ref()
            .filter(|_| is_own)
            .map(SpokenDevices::device_word);
        self.stage_store_links(next, spoken, candidate, notices)?;
        if let Some(word) = word {
            keep_device_word(candidate, word)?;
        }
        Ok(())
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
        self.stage_store_links(next, None, candidate, notices)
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
        spoken: Option<SpokenDevices>,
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
        let mut person = match held.and_then(Person::into_listed) {
            Some(mut person)
                if person.linked.as_ref() == Some(&next) && person.list.has_same_devices(&list) =>
            {
                if let (Some(at), Some(spoken)) = (at, spoken) {
                    remember_spoken(&mut person.spoken, spoken);
                    write_spoken(&mut candidate.persons[at], &person);
                }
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
        if let Some(spoken) = spoken {
            remember_spoken(&mut person.spoken, spoken);
        }
        let at = at.unwrap_or_else(|| {
            candidate.persons.push(proto::StoredPerson::default());
            candidate.persons.len() - 1
        });
        let digest = account.digest();
        for contact in &candidate.pairwise_contacts {
            if contact.claimed_account.is_some() && person_of(contact)? == Some(digest) {
                let former = &mut candidate.persons[at].former_ids;
                former.push(contact.member_id.clone());
            }
        }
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
}

/// What a device said in its chat.
struct Heard {
    devices: LinkedDevices,
    /// For others to check, unless the device said that it was removed.
    spoken: Option<SpokenDevices>,
}

impl Heard {
    fn verify(
        said: &proto::SignedLinkedDevices,
        by: MemberId,
        key: &SigningPublicKey,
    ) -> Result<Self, LinkError> {
        let devices = said.devices.as_ref();
        let devices = devices.ok_or(LinkError::Malformed("a statement without devices"))?;
        if said.said_by != by.as_bytes() {
            return Err(LinkError::BadSignature);
        }
        let devices = LinkedDevices::verify(devices)?;
        let spoken = SpokenDevices::heard(&devices, by, key, &said.signature)?;
        Ok(Self { devices, spoken })
    }
}

/// What this client knows of its own person's linked devices.
pub(in crate::client::transaction) fn own_links(
    candidate: &proto::ClientCheckpoint,
) -> Result<Option<LinkedDevices>, Error> {
    let Some(at) = own_account(candidate)?.and_then(|own| position(candidate, &own.person_id()))
    else {
        return Ok(None);
    };
    Ok(decode(&candidate.persons[at])?.linked)
}

/// Keeps the first word of each of this user's devices. It outlasts the device, to
/// show in its groups that it was the user's.
fn keep_device_word(
    candidate: &mut proto::ClientCheckpoint,
    word: proto::DeviceWord,
) -> Result<(), Error> {
    let known = own_device_words(candidate)?;
    if known.iter().any(|known| known.said_by == word.said_by) {
        return Ok(());
    }
    let own = own_account(candidate)?.ok_or(Error::Serialization)?;
    let at = position(candidate, &own.person_id()).ok_or(Error::Serialization)?;
    let words = &mut candidate.persons[at].device_words;
    if words.len() >= MAX_DEVICE_WORDS {
        words.remove(0);
    }
    words.push(word.encode_to_vec());
    Ok(())
}

pub(in crate::client::transaction) fn own_device_words(
    candidate: &proto::ClientCheckpoint,
) -> Result<Vec<proto::DeviceWord>, Error> {
    let own = own_account(candidate)?.and_then(|own| position(candidate, &own.person_id()));
    let words = own.map_or(&[][..], |at| &candidate.persons[at].device_words);
    let read = |word: &Vec<u8>| proto::DeviceWord::decode(word.as_slice());
    let words: Result<_, _> = words.iter().map(read).collect();
    words.map_err(|_| Error::Serialization)
}

pub(super) fn pairwise_payload(body: proto::pairwise_payload::Body) -> proto::PairwisePayload {
    proto::PairwisePayload {
        version: PAIRWISE_PAYLOAD_VERSION,
        accepts_sealed: true,
        body: Some(body),
        ..Default::default()
    }
}
