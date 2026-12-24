// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One payload to every device of a person, and a copy to the user's other
//! devices, in one transaction. Each device has its own chat and its own queue,
//! so one that cannot be reached holds up nobody else.

use super::copies::{copy_id, own_devices_id};
use super::lists::{Notices, blocked_person_of};
use super::waiting::{Shared, fits, is_queued, is_ready, wait};
use super::{CopyFor, contact_position, own_account, person_of, position};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::{
    direct_application_payload, is_blocked, is_receipt, is_written_by_user, take_retired_floor,
};
use crate::client::{ClientOutput, OutboundItem};
use crate::directory::{DirectoryError, PersonId};
use crate::identity::{ContactCard, MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, PAIRWISE_PAYLOAD_VERSION, proto};

/// Undelivered items past which this client stops adding notes about rejected
/// devices. The rest go out as these are delivered.
const MAX_PENDING_BEFORE_NOTES_WAIT: usize = MAX_PENDING_OUTBOUND_ENTRIES / 2;
const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;

pub(super) struct FanOut<'a> {
    pub(super) id: &'a str,
    pub(super) payload: proto::PairwisePayload,
    pub(super) person: [u8; 32],
    pub(super) devices: Vec<MemberId>,
    /// Set on copies to the user's own devices.
    pub(super) conversation_id: &'a str,
    pub(super) own_relay_urls: &'a [String],
    /// Refuse to send when every device would lose a message for it.
    pub(super) must_reach_one: bool,
}

impl FanOut<'_> {
    fn copy(&self) -> CopyFor<'_> {
        CopyFor {
            person: Some(self.person),
            conversation_id: self.conversation_id,
        }
    }

    fn application(&self) -> Option<&proto::DirectApplication> {
        match &self.payload.body {
            Some(proto::pairwise_payload::Body::DirectApplication(application)) => {
                Some(application)
            }
            _ => None,
        }
    }

    fn is_typing(&self) -> bool {
        self.application().is_some_and(|application| {
            matches!(
                application.body,
                Some(proto::direct_application::Body::Typing(_))
            )
        })
    }
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn stage_send_to_person(
        &self,
        send: &proto::SendToPerson,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        use proto::send_to_person::To;
        let application = send.application.clone().ok_or(Error::MalformedBundle)?;
        let card = self.introduction(send, &application)?;
        let payload = direct_application_payload(application.clone(), card);
        let conversation_id = match send.to.as_ref().ok_or(Error::MalformedBundle)? {
            To::PersonId(id) => {
                let person = id.as_slice().try_into().map_err(|_| Error::InvalidKey)?;
                self.stage_to_person(
                    person,
                    send,
                    &application,
                    payload.clone(),
                    candidate,
                    output,
                    notices,
                )?
            }
            To::MemberId(member) => {
                let member = MemberId::from_bytes(member)?;
                let index = contact_position(candidate, &member).ok_or(Error::InvalidKey)?;
                match self.stage_person_of(index, candidate)? {
                    Some(person) => self.stage_to_person(
                        person,
                        send,
                        &application,
                        payload.clone(),
                        candidate,
                        output,
                        notices,
                    )?,
                    None => {
                        let items = self.stage_send_direct_application(
                            &proto::SendDirectApplication {
                                recipient_member_id: member.as_bytes().to_vec(),
                                application: Some(application.clone()),
                                sender_contact_card: send.sender_contact_card.clone(),
                            },
                            candidate,
                        )?;
                        queue(output, items);
                        hex(member.as_bytes())
                    }
                }
            }
        };
        if !is_shared_with_own_devices(&application) {
            return Ok(());
        }
        let id = application.application_id.clone();
        self.stage_to_own_devices(
            &id,
            payload,
            &conversation_id,
            &send.own_relay_urls,
            candidate,
            output,
            notices,
        )
    }

    /// This user's card, which goes with messages only.
    fn introduction(
        &self,
        send: &proto::SendToPerson,
        application: &proto::DirectApplication,
    ) -> Result<Vec<u8>, Error> {
        let card = &send.sender_contact_card;
        if !card.is_empty() && ContactCard::decode(card)?.member_id() != self.member_id()? {
            return Err(Error::InvalidSignature);
        }
        Ok(match application.body {
            Some(proto::direct_application::Body::Message(_)) => card.clone(),
            _ => Vec::new(),
        })
    }

    /// The person a message to the contact at `index` reaches, or `None` when
    /// it is for that device alone: it has not proved whose it is, the user has
    /// not accepted its person, or it is another device of the user's own.
    fn stage_person_of(
        &self,
        index: usize,
        candidate: &proto::ClientCheckpoint,
    ) -> Result<Option<[u8; 32]>, Error> {
        let contact = &candidate.pairwise_contacts[index];
        let own = own_account(candidate)?.map(|own| own.digest());
        Ok(person_of(contact)?.filter(|person| {
            contact.joined
                && own.as_ref() != Some(person)
                && position(candidate, &PersonId::Account(*person))
                    .is_some_and(|at| candidate.persons[at].is_contact)
        }))
    }

    /// Returns the conversation's id.
    #[allow(clippy::too_many_arguments)]
    fn stage_to_person(
        &self,
        person: [u8; 32],
        send: &proto::SendToPerson,
        application: &proto::DirectApplication,
        payload: proto::PairwisePayload,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<String, Error> {
        let id = PersonId::Account(person);
        let at = position(candidate, &id).ok_or(DirectoryError::NoList)?;
        if !candidate.persons[at].is_contact {
            return Err(DirectoryError::NotAContact.into());
        }
        let local = self.member_id()?;
        let mut devices = self
            .person_in(candidate, &id)?
            .ok_or(Error::Serialization)?
            .effective_devices();
        devices.retain(|device| *device != local);
        if devices.is_empty() {
            return Err(DirectoryError::NoDevices.into());
        }
        self.stage_fan_out(
            FanOut {
                id: &application.application_id,
                payload,
                person,
                devices,
                conversation_id: "",
                own_relay_urls: &send.own_relay_urls,
                must_reach_one: is_written_by_user(application),
            },
            candidate,
            output,
            notices,
        )?;
        Ok(hex(&person))
    }

    /// Sends `payload` to this user's other devices. Without an account or a
    /// list there are none.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stage_to_own_devices(
        &self,
        id: &str,
        payload: proto::PairwisePayload,
        conversation_id: &str,
        own_relay_urls: &[String],
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let devices = self.own_devices(candidate)?;
        let (Some(own), false) = (own_account(candidate)?, devices.is_empty()) else {
            return Ok(());
        };
        let fan_out = FanOut {
            id: &own_devices_id(id),
            payload,
            person: own.digest(),
            devices,
            conversation_id,
            own_relay_urls,
            must_reach_one: false,
        };
        self.stage_fan_out(fan_out, candidate, output, notices)
    }

    /// What the user decided about a contact, with what this device knows of the
    /// contact's linked devices, for one that never met them.
    pub(super) fn stage_tell_own_devices(
        &self,
        tell: &proto::TellOwnDevices,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let mut decision = tell.decision.clone().ok_or(Error::MalformedBundle)?;
        if decision.kind() == proto::ContactDecisionKind::Accepted
            && let Some(account) = &decision.account
            && let Some(at) = position(candidate, &super::stored_name(account)?.person_id())
        {
            decision.linked_devices = candidate.persons[at].linked_devices.clone();
        }
        let Some(own) = own_account(candidate)? else {
            return Ok(());
        };
        let mut devices = self.own_devices(candidate)?;
        if !tell.only_member_id.is_empty() {
            devices.retain(|device| device.as_bytes().as_slice() == tell.only_member_id);
        }
        let fan_out = FanOut {
            id: &own_devices_id(&tell.note_id),
            payload: device_note(&tell.note_id, proto::device_note::Body::Decision(decision)),
            person: own.digest(),
            devices,
            conversation_id: "",
            own_relay_urls: &tell.own_relay_urls,
            must_reach_one: false,
        };
        self.stage_fan_out(fan_out, candidate, output, notices)
    }

    pub(super) fn stage_fan_out(
        &self,
        fan_out: FanOut,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let shared = Shared::new(&fan_out.payload);
        let mut copies = Vec::new();
        for (copy, device) in fan_out.devices.iter().enumerate() {
            if let Some(index) =
                self.stage_open(fan_out.person, fan_out.own_relay_urls, device, candidate)?
            {
                copies.push((copy_id(fan_out.id, copy, device), index));
            }
        }
        if copies.is_empty() && fan_out.must_reach_one {
            return Err(DirectoryError::NoDevices.into());
        }
        let takes_one =
            |index: &usize| is_ready(candidate, output, *index) || fits(candidate, *index, &shared);
        if fan_out.must_reach_one && !copies.iter().any(|(_, index)| takes_one(index)) {
            return Err(Error::ClientFull("undelivered messages to this contact"));
        }
        for (item_id, index) in copies {
            self.stage_copy(
                &fan_out, &shared, item_id, index, candidate, output, notices,
            )?;
        }
        Ok(())
    }

    /// Opens a chat with a device this client has none with, so it can be asked
    /// into a group: one of the user's own, or of a person they added.
    pub(in crate::client::transaction) fn stage_open_for_group(
        &self,
        person_id: [u8; 32],
        own_relay_urls: &[String],
        device: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if let Some(index) = self.stage_open(person_id, own_relay_urls, device, candidate)? {
            queue(output, self.stage_open_chat(index, candidate)?);
        }
        Ok(())
    }

    /// The contact for `device`, made from the card on the person's list the
    /// first time something is sent to it. `None` for a device that is blocked
    /// or that named another account: it would refuse the payload. Nor for one
    /// whose card names the mailbox of a chat that is open with someone else. A
    /// contact that exists stays as it is, whatever a list says about it.
    fn stage_open(
        &self,
        person_id: [u8; 32],
        own_relay_urls: &[String],
        device: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Option<usize>, Error> {
        if is_blocked(candidate, *device) || blocked_person_of(candidate, *device).is_some() {
            return Ok(None);
        }
        if let Some(index) = contact_position(candidate, device) {
            let is_theirs = person_of(&candidate.pairwise_contacts[index])?
                .is_none_or(|person| person == person_id);
            return Ok(is_theirs.then_some(index));
        }
        let person = self
            .person_in(candidate, &PersonId::Account(person_id))?
            .ok_or(Error::Serialization)?;
        let Some(card) = person.list().and_then(|list| list.card_of(device)) else {
            return Ok(None);
        };
        let is_anothers = |contact: &proto::StoredPairwiseContact| {
            !contact.identity.is_empty() && contact.mailbox_address == card.mailbox_address()
        };
        if candidate.pairwise_contacts.iter().any(is_anothers) {
            return Ok(None);
        }
        let key_package_floor = take_retired_floor(candidate, *device);
        candidate
            .pairwise_contacts
            .push(proto::StoredPairwiseContact {
                member_id: device.as_bytes().to_vec(),
                mailbox_address: card.mailbox_address().to_vec(),
                relay_url: card.relay_urls().first().cloned().unwrap_or_default(),
                own_relay_urls: own_relay_urls.to_vec(),
                relationship: CONTACT,
                key_package_floor,
                opened_for: person_id.to_vec(),
                ..Default::default()
            });
        Ok(Some(candidate.pairwise_contacts.len() - 1))
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_copy(
        &self,
        fan_out: &FanOut,
        shared: &Shared,
        item_id: String,
        index: usize,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        if is_queued(candidate, index, &item_id) {
            return Ok(());
        }
        if is_ready(candidate, output, index) {
            let payload =
                super::address(candidate, index, fan_out.copy(), fan_out.payload.clone())?;
            let items = self.stage_addressed_payload(&item_id, index, payload, candidate)?;
            queue(output, items);
            return Ok(());
        }
        let is_open = !candidate.pairwise_contacts[index].group_id.is_empty();
        if fan_out.is_typing() || is_open && fan_out.application().is_some_and(is_receipt) {
            return Ok(());
        }
        wait(candidate, index, item_id, fan_out.copy(), shared, notices)?;
        queue(output, self.stage_open_chat(index, candidate)?);
        Ok(())
    }

    /// Tells each own device, and each contact that names an account, which
    /// devices this one rejected, as fast as the queue empties. A contact with
    /// no account holds no list the rejection could apply to. Who was told is
    /// kept with their chat, so a crash repeats nothing.
    pub(super) fn stage_tell_rejections(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let Some(own) = own_account(candidate)? else {
            return Ok(());
        };
        let Some(at) = position(candidate, &own.person_id()) else {
            return Ok(());
        };
        let local = self.member_id()?;
        let rejected: Vec<_> = candidate.persons[at]
            .rejections
            .iter()
            .filter(|rejection| rejection.rejected_by == local.as_bytes())
            .map(|rejection| rejection.member_id.clone())
            .collect();
        for contact in &mut candidate.pairwise_contacts {
            contact
                .told_rejections
                .retain(|told| rejected.contains(told));
        }
        for member in rejected {
            for index in 0..candidate.pairwise_contacts.len() {
                let contact = &candidate.pairwise_contacts[index];
                if contact.relationship != CONTACT
                    || contact.group_id.is_empty()
                    || contact.claimed_account.is_none()
                    || contact.told_rejections.contains(&member)
                {
                    continue;
                }
                if candidate.pending_outbound.len() + output.outbound.len()
                    >= MAX_PENDING_BEFORE_NOTES_WAIT
                {
                    return Ok(());
                }
                let note_id = format!("{command_id}:rejected:{index}");
                let note = device_note(
                    &note_id,
                    proto::device_note::Body::RejectedMemberId(member.clone()),
                );
                let items = self.stage_pairwise_payload(&note_id, index, note, candidate)?;
                queue(output, items);
                candidate.pairwise_contacts[index]
                    .told_rejections
                    .push(member.clone());
            }
        }
        Ok(())
    }
}

pub(super) fn device_note(note_id: &str, body: proto::device_note::Body) -> proto::PairwisePayload {
    proto::PairwisePayload {
        version: PAIRWISE_PAYLOAD_VERSION,
        accepts_sealed: true,
        body: Some(proto::pairwise_payload::Body::DeviceNote(
            proto::DeviceNote {
                note_id: note_id.to_owned(),
                body: Some(body),
            },
        )),
        ..Default::default()
    }
}

/// What the user did in the chat, which their other devices show too. A
/// delivery receipt, typing, and what a device sends on its own are not.
fn is_shared_with_own_devices(application: &proto::DirectApplication) -> bool {
    use proto::direct_application::Body;
    is_written_by_user(application)
        || matches!(
            application.body,
            Some(
                Body::ReadReceipt(_)
                    | Body::EphemeralState(_)
                    | Body::ScreenshotNotice(_)
                    | Body::RelayRecommendation(_)
            )
        )
}

pub(super) fn queue(output: &mut ClientOutput, items: Vec<proto::OutboundItem>) {
    output
        .outbound
        .extend(items.into_iter().map(|inner| OutboundItem { inner }));
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
