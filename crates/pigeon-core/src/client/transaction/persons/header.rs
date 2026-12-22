// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a 1:1 payload says about who its two ends are, and when a device
//! joins a person because of it.

use super::lists::{Notices, blocked_person, drop_device, report_conflict};
use super::{contact_position, own_account, person_of, position, stored_name};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::directory::{AccountName, DirectoryError, PersonId};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{MAX_STABLE_ID_BYTES, proto};

/// What a header made of its sender.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::client::transaction) enum ReceivedHeader {
    Contact,
    /// The sender is a device of someone this user blocked. Its chat is gone.
    Blocked,
}

const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;

/// The header for what this client sends the contact at `index`, or `None`
/// when the host has not said which account this device belongs to.
/// `conversation_id` is set on a copy to one of the user's own devices.
///
/// The recipient is the account the contact named itself, or, before it named
/// one, the person this payload is meant for. A device that belongs to someone
/// else refuses it, so listing another person's device gets nothing shown.
fn person_header(
    candidate: &proto::ClientCheckpoint,
    index: usize,
    conversation_id: &str,
) -> Result<Option<proto::PersonHeader>, Error> {
    let Some(sender) = own_account(candidate)? else {
        return Ok(None);
    };
    let contact = &candidate.pairwise_contacts[index];
    let held = |id: &[u8; 32]| {
        position(candidate, &PersonId::Account(*id))
            .map(|at| Ok::<_, Error>(super::decode(&candidate.persons[at])?.list))
            .transpose()
    };
    let recipient_list = match person_of(contact)? {
        Some(id) => held(&id)?,
        None => None,
    };
    let recipient = match (&contact.claimed_account, &recipient_list) {
        (Some(claimed), _) => Some(claimed.clone()),
        (None, Some(list)) => Some(list.list().account().to_proto()),
        (None, None) => None,
    };
    Ok(Some(proto::PersonHeader {
        sender_list: held(&sender.digest())?.map(|list| list.stamp()),
        recipient_list: recipient_list.map(|list| list.stamp()),
        sender: Some(sender.to_proto()),
        recipient,
        conversation_id: conversation_id.to_owned(),
    }))
}

/// Fills in who `payload` is from and for, and attaches the sender's own
/// device list if this chat has not had it.
pub(in crate::client::transaction) fn address(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
    conversation_id: &str,
    payload: proto::PairwisePayload,
) -> Result<proto::PairwisePayload, Error> {
    let person = person_header(candidate, index, conversation_id)?;
    let own_list = own_account(candidate)?
        .and_then(|own| position(candidate, &own.person_id()))
        .map(|at| candidate.persons[at].signed_list.clone());
    let contact = &mut candidate.pairwise_contacts[index];
    let sender_device_list = match (own_list, &person) {
        (Some(list), Some(header)) => {
            let digest = header.sender_list.as_ref().map(|stamp| &stamp.digest);
            if digest == Some(&contact.told_own_list) {
                Vec::new()
            } else {
                contact.told_own_list = digest.cloned().unwrap_or_default();
                list
            }
        }
        _ => Vec::new(),
    };
    Ok(proto::PairwisePayload {
        person,
        sender_device_list,
        ..payload
    })
}

struct Header {
    sender: Option<AccountName>,
    recipient: Option<AccountName>,
}

fn validate(header: &proto::PersonHeader) -> Result<Header, Error> {
    let named = |name: &Option<proto::AccountName>| {
        name.as_ref()
            .map(AccountName::from_proto)
            .transpose()
            .map_err(|_| Error::MalformedBundle)
    };
    let conversation = &header.conversation_id;
    let stamps = [&header.sender_list, &header.recipient_list];
    if conversation.len() > MAX_STABLE_ID_BYTES
        || !conversation.bytes().all(|byte| byte.is_ascii_hexdigit())
        || stamps
            .into_iter()
            .flatten()
            .any(|stamp| stamp.version == 0 || stamp.digest.len() != 32)
    {
        return Err(Error::MalformedBundle);
    }
    Ok(Header {
        sender: named(&header.sender)?,
        recipient: named(&header.recipient)?,
    })
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Takes in what a payload that MLS authenticated as `member`'s says about
    /// accounts, before anything decides whether to show or hold it. The
    /// account it names as its own is only the contact's claim until a list
    /// agrees. A payload for an account that is not this device's is refused,
    /// so someone who lists this device under their account gets nothing shown
    /// here.
    pub(in crate::client::transaction) fn stage_receive_header(
        &self,
        member: &MemberId,
        payload: &proto::PairwisePayload,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<ReceivedHeader, Error> {
        let Some(header) = &payload.person else {
            return Ok(ReceivedHeader::Contact);
        };
        let names = validate(header)?;
        if let (Some(own), Some(recipient)) = (own_account(candidate)?, &names.recipient)
            && own != *recipient
        {
            return Err(Error::InvalidSignature);
        }
        if let Some(sender) = &names.sender {
            let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
            if blocked_person(candidate, &sender.digest()).is_some() {
                drop_device(candidate, &sender.digest(), index)?;
                return Ok(ReceivedHeader::Blocked);
            }
            claim(&mut candidate.pairwise_contacts[index], sender);
            self.stage_offered_list(member, sender, &payload.sender_device_list, candidate)?;
            self.stage_take_offer(member, candidate, notices)?;
            self.stage_join(member, candidate, notices)?;
        }
        let quotes = [
            (&names.sender, &header.sender_list),
            (&names.recipient, &header.recipient_list),
        ];
        for (account, stamp) in quotes {
            if let (Some(account), Some(stamp)) = (account, stamp) {
                compare_stamp(candidate, member, account, stamp, notices)?;
            }
        }
        Ok(ReceivedHeader::Contact)
    }

    /// Keeps a list the sender attached, if a pinned key signed it for the
    /// account the sender names. Another one is ignored and not refused: the
    /// message it came with is still good, and the two hosts' apps may pin
    /// different keys while a directory changes keys.
    fn stage_offered_list(
        &self,
        member: &MemberId,
        sender: &AccountName,
        signed: &[u8],
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<(), Error> {
        let Some(directory) = self.directory.as_ref().filter(|_| !signed.is_empty()) else {
            return Ok(());
        };
        if let Ok(list) = directory.verify(signed)
            && list.list().account() == sender
        {
            let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
            candidate.pairwise_contacts[index].offered_list = signed.to_vec();
        }
        Ok(())
    }

    /// Takes the list `member` offered, once it is about someone the user has
    /// a conversation with, or about this user. A stranger's waits with the
    /// stranger, so strangers never use up the lists this client can hold.
    pub(super) fn stage_take_offer(
        &self,
        member: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let index = contact_position(candidate, member).ok_or(Error::Serialization)?;
        let offered = &candidate.pairwise_contacts[index].offered_list;
        let Some(directory) = self.directory.as_ref().filter(|_| !offered.is_empty()) else {
            return Ok(());
        };
        let Ok(list) = directory.verify(offered) else {
            candidate.pairwise_contacts[index].offered_list.clear();
            return Ok(());
        };
        let account = list.list().account().clone();
        let version = list.list().version();
        let claims = Some(account.to_proto());
        let listed = |contact: &proto::StoredPairwiseContact| {
            MemberId::from_bytes(&contact.member_id).is_ok_and(|device| list.lists(&device))
        };
        let is_wanted = position(candidate, &account.person_id()).is_some()
            || own_account(candidate)?.as_ref() == Some(&account)
            || candidate.pairwise_contacts.iter().any(|contact| {
                contact.relationship == CONTACT
                    && contact.claimed_account == claims
                    && listed(contact)
            });
        if !is_wanted {
            return Ok(());
        }
        candidate.pairwise_contacts[index].offered_list.clear();
        match self.stage_take_list(list, None, candidate, notices) {
            Err(Error::Directory(DirectoryError::Conflict { .. })) => {
                report_conflict(candidate, &account, version, Some(*member), notices);
                Ok(())
            }
            Err(Error::Directory(_)) => Ok(()),
            taken => taken,
        }
    }

    /// Joins `member` to the person it named, once that person speaks through
    /// it. A person is a contact when any of their devices is, so the others
    /// need no message request.
    pub(super) fn stage_join(
        &self,
        member: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let Some(index) = contact_position(candidate, member) else {
            return Ok(());
        };
        let Some(claimed) = &candidate.pairwise_contacts[index].claimed_account else {
            return Ok(());
        };
        let account = stored_name(claimed)?;
        let id = account.person_id();
        let Some(person) = self.person_in(candidate, &id)? else {
            return Ok(());
        };
        if !person.speaks_through(member) {
            return Ok(());
        }
        let is_own = own_account(candidate)?.as_ref() == Some(&account);
        let at = position(candidate, &id).ok_or(Error::Serialization)?;
        let contact = &mut candidate.pairwise_contacts[index];
        let was_contact = candidate.persons[at].is_contact;
        if !is_own && contact.relationship == CONTACT {
            candidate.persons[at].is_contact = true;
        }
        if is_own || candidate.persons[at].is_contact {
            contact.relationship = CONTACT;
            contact.introduction_received = false;
            contact.introduction_sent = false;
        }
        if !contact.joined {
            contact.joined = true;
            if !is_own {
                notices.push(
                    "joined",
                    proto::app_event::Body::DeviceJoinedPerson(proto::DeviceJoinedPerson {
                        account: Some(account.to_proto()),
                        member_id: member.as_bytes().to_vec(),
                    }),
                );
            }
        }
        if !was_contact && candidate.persons[at].is_contact {
            self.stage_join_all(&id, candidate, notices)?;
        }
        Ok(())
    }

    /// Joins every contact that named the account of `id`.
    pub(super) fn stage_join_all(
        &self,
        id: &PersonId,
        candidate: &mut proto::ClientCheckpoint,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let mut members = Vec::new();
        for contact in &candidate.pairwise_contacts {
            if let Some(claimed) = &contact.claimed_account
                && stored_name(claimed)?.person_id() == *id
            {
                members.push(MemberId::from_bytes(&contact.member_id)?);
            }
        }
        members
            .iter()
            .try_for_each(|member| self.stage_join(member, candidate, notices))
    }
}

/// Records the account a contact names as its own. One that was opened from
/// the list of somebody else is a stranger again: the user asked for that
/// person, not for whoever owns the device.
fn claim(contact: &mut proto::StoredPairwiseContact, account: &AccountName) {
    let claimed = Some(account.to_proto());
    if contact.claimed_account != claimed {
        contact.joined = false;
        contact.offered_list.clear();
    }
    contact.claimed_account = claimed;
    if !contact.opened_for.is_empty() && contact.opened_for != account.digest() {
        contact.relationship = proto::PairwiseRelationship::IncomingRequest as i32;
        contact.introduction_received = false;
    }
    contact.opened_for.clear();
}

/// Compares the list a contact quoted with the one held. The host is asked
/// once for each newer version, and told once about each conflict.
fn compare_stamp(
    candidate: &mut proto::ClientCheckpoint,
    member: &MemberId,
    account: &AccountName,
    stamp: &proto::ListStamp,
    notices: &mut Notices,
) -> Result<(), Error> {
    let is_contact = contact_position(candidate, member)
        .is_some_and(|index| candidate.pairwise_contacts[index].relationship == CONTACT);
    let Some(at) = position(candidate, &account.person_id()).filter(|_| is_contact) else {
        return Ok(());
    };
    let stored = &mut candidate.persons[at];
    let held = super::decode(stored)?.list;
    let version = held.list().version();
    if stamp.version == version && stamp.digest != held.digest() {
        report_conflict(candidate, account, version, Some(*member), notices);
    } else if stamp.version > version.max(stored.wanted_version) {
        stored.wanted_version = stamp.version;
        notices.push(
            "list-wanted",
            proto::app_event::Body::DeviceListWanted(proto::DeviceListWanted {
                account: Some(account.to_proto()),
                version: stamp.version,
            }),
        );
    }
    Ok(())
}
