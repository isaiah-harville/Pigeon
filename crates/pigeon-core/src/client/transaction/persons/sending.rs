// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One payload to every device of a person, and a copy to the user's other
//! devices, in one transaction. Each device has its own chat and its own share
//! of the queue, so one that cannot be reached holds up nobody else.

use prost::Message;

use super::lists::{Notices, blocked_person_of};
use super::{contact_position, own_account, person_of, position};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::{
    MAX_PENDING_BYTES_PER_CONTACT, MAX_PENDING_PER_CONTACT, direct_application_payload, is_blocked,
    is_receipt, is_written_by_user, pending_for, take_retired_floor,
};
use crate::client::{ClientOutput, OutboundItem};
use crate::directory::{DirectoryError, PersonId};
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, PAIRWISE_PAYLOAD_VERSION, proto};

/// Payloads that may wait for a device whose share of the queue is full.
const MAX_WAITING: usize = 256;
const MAX_WAITING_BYTES: usize = 1024 * 1024;
/// Undelivered items past which this client stops adding notes about rejected
/// devices. The rest go out as these are delivered.
const MAX_PENDING_BEFORE_NOTES_WAIT: usize = MAX_PENDING_OUTBOUND_ENTRIES / 2;
const CONTACT: i32 = proto::PairwiseRelationship::Contact as i32;

const COPY_MARK: &str = "#";

/// The id one device's copy is queued under. The first copy keeps the message
/// id, so a person with one device looks as they always did.
fn copy_id(id: &str, copy: usize, device: &MemberId) -> String {
    if copy == 0 {
        return id.to_owned();
    }
    let device: String = device.as_bytes()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{id}{COPY_MARK}{device}")
}

/// Whether `item_id` names a copy of what was sent as `id`.
pub(in crate::client::transaction) fn is_copy_of(item_id: &str, id: &str) -> bool {
    item_id
        .strip_prefix(id)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(COPY_MARK))
}

/// A payload for the devices of one person.
struct FanOut<'a> {
    id: &'a str,
    payload: proto::PairwisePayload,
    person: [u8; 32],
    devices: Vec<MemberId>,
    /// Set on copies to the user's own devices.
    conversation_id: &'a str,
    own_relay_urls: &'a [String],
}

/// What became of one device's copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copy {
    /// Encrypted, or waiting for its turn.
    Queued,
    /// Not worth waiting for: a receipt to a device that is behind, or typing
    /// in a chat that is not open.
    Dropped,
    /// The device has no room left.
    Missed,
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
        let conversation_id = match send.to.as_ref().ok_or(Error::MalformedBundle)? {
            To::PersonId(id) => {
                let person = id.as_slice().try_into().map_err(|_| Error::InvalidKey)?;
                self.stage_to_person(person, send, &application, candidate, output, notices)?
            }
            To::MemberId(member) => {
                let member = MemberId::from_bytes(member)?;
                let index = contact_position(candidate, &member).ok_or(Error::InvalidKey)?;
                let contact = &candidate.pairwise_contacts[index];
                match person_of(contact)?.filter(|_| contact.joined) {
                    Some(person) => self.stage_to_person(
                        person,
                        send,
                        &application,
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
            direct_application_payload(application, Vec::new()),
            &conversation_id,
            &send.own_relay_urls,
            candidate,
            output,
            notices,
        )
    }

    /// Returns the conversation's id.
    fn stage_to_person(
        &self,
        person: [u8; 32],
        send: &proto::SendToPerson,
        application: &proto::DirectApplication,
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
        let reached = self.stage_fan_out(
            FanOut {
                id: &application.application_id,
                payload: direct_application_payload(application.clone(), Vec::new()),
                person,
                devices,
                conversation_id: "",
                own_relay_urls: &send.own_relay_urls,
            },
            candidate,
            output,
            notices,
        )?;
        if !reached && is_written_by_user(application) {
            return Err(Error::ClientFull("undelivered messages to this contact"));
        }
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
            // Never the message id itself: the host learns that one from the
            // copies the other person gets.
            id: &format!("{id}{COPY_MARK}own"),
            payload,
            person: own.digest(),
            devices,
            conversation_id,
            own_relay_urls,
        };
        self.stage_fan_out(fan_out, candidate, output, notices)
            .map(drop)
    }

    /// Returns whether any device got a copy.
    fn stage_fan_out(
        &self,
        fan_out: FanOut,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<bool, Error> {
        let mut reached = false;
        let mut missed = Vec::new();
        for (copy, device) in fan_out.devices.iter().enumerate() {
            let Some(index) = self.stage_open(&fan_out, device, candidate)? else {
                continue;
            };
            let item_id = copy_id(fan_out.id, copy, device);
            match self.stage_copy(&fan_out, &item_id, index, candidate, output)? {
                Copy::Queued => reached = true,
                Copy::Dropped => {}
                Copy::Missed => missed.push(*device),
            }
        }
        if reached {
            for device in missed {
                notices.push(
                    "missed",
                    proto::app_event::Body::DeviceMissedMessage(proto::DeviceMissedMessage {
                        member_id: device.as_bytes().to_vec(),
                        message_id: fan_out
                            .id
                            .split(COPY_MARK)
                            .next()
                            .unwrap_or_default()
                            .to_owned(),
                    }),
                );
            }
        }
        Ok(reached)
    }

    /// The contact for `device`, made from the card on the person's list the
    /// first time something is sent to it. `None` for a device that is blocked
    /// or that named another account: it would refuse the payload. A contact
    /// that exists stays as it is, whatever a list says about it.
    fn stage_open(
        &self,
        fan_out: &FanOut,
        device: &MemberId,
        candidate: &mut proto::ClientCheckpoint,
    ) -> Result<Option<usize>, Error> {
        if is_blocked(candidate, *device) || blocked_person_of(candidate, *device).is_some() {
            return Ok(None);
        }
        if let Some(index) = contact_position(candidate, device) {
            let is_theirs = person_of(&candidate.pairwise_contacts[index])?
                .is_none_or(|person| person == fan_out.person);
            return Ok(is_theirs.then_some(index));
        }
        let person = self
            .person_in(candidate, &PersonId::Account(fan_out.person))?
            .ok_or(Error::Serialization)?;
        let Some(card) = person.list().and_then(|list| list.card_of(device)) else {
            return Ok(None);
        };
        let key_package_floor = take_retired_floor(candidate, *device);
        candidate
            .pairwise_contacts
            .push(proto::StoredPairwiseContact {
                member_id: device.as_bytes().to_vec(),
                mailbox_address: card.mailbox_address().to_vec(),
                relay_url: card.relay_urls().first().cloned().unwrap_or_default(),
                own_relay_urls: fan_out.own_relay_urls.to_vec(),
                relationship: CONTACT,
                key_package_floor,
                opened_for: fan_out.person.to_vec(),
                ..Default::default()
            });
        Ok(Some(candidate.pairwise_contacts.len() - 1))
    }

    /// Queues one device's copy within its share. What does not fit waits
    /// unencrypted, in order, so a relay that is down for a while loses
    /// nothing.
    fn stage_copy(
        &self,
        fan_out: &FanOut,
        item_id: &str,
        index: usize,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<Copy, Error> {
        let application = match &fan_out.payload.body {
            Some(proto::pairwise_payload::Body::DirectApplication(application)) => {
                Some(application)
            }
            _ => None,
        };
        let is_typing = application.is_some_and(|application| {
            matches!(
                application.body,
                Some(proto::direct_application::Body::Typing(_))
            )
        });
        let contact = &candidate.pairwise_contacts[index];
        let is_open = !contact.group_id.is_empty();
        let is_behind = !has_room(candidate, index, fan_out.devices.len())
            || is_open && !contact.queued.is_empty();
        if is_typing && !is_open || application.is_some_and(is_receipt) && is_behind {
            return Ok(Copy::Dropped);
        }
        let waiting = &contact.queued;
        let waiting_bytes: usize = waiting.iter().map(|queued| queued.payload.len()).sum();
        if (is_behind || !is_open)
            && (waiting.len() >= MAX_WAITING || waiting_bytes >= MAX_WAITING_BYTES)
        {
            return Ok(Copy::Missed);
        }
        let payload = super::header::address(
            candidate,
            index,
            fan_out.conversation_id,
            fan_out.payload.clone(),
        )?;
        if is_open && is_behind && !is_typing {
            candidate.pairwise_contacts[index]
                .queued
                .push(proto::QueuedPairwisePayload {
                    item_id: item_id.to_owned(),
                    payload: payload.encode_to_vec(),
                });
            return Ok(Copy::Queued);
        }
        queue(
            output,
            self.stage_addressed_payload(item_id, index, payload, candidate)?,
        );
        Ok(Copy::Queued)
    }

    /// Encrypts what waited for a device as its share of the queue empties.
    pub(super) fn stage_send_waiting(
        &self,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        for index in 0..candidate.pairwise_contacts.len() {
            let contact = &candidate.pairwise_contacts[index];
            if contact.group_id.is_empty() || contact.queued.is_empty() {
                continue;
            }
            let devices = self.siblings(candidate, index)?;
            let mut queued = output.outbound.len();
            while !candidate.pairwise_contacts[index].queued.is_empty()
                && has_room(candidate, index, devices)
                && queued < MAX_PENDING_PER_CONTACT / devices
            {
                let next = candidate.pairwise_contacts[index].queued.remove(0);
                let payload = proto::PairwisePayload::decode(next.payload.as_slice())
                    .map_err(|_| Error::Serialization)?;
                queue(
                    output,
                    self.stage_addressed_payload(&next.item_id, index, payload, candidate)?,
                );
                queued += 1;
            }
        }
        Ok(())
    }

    /// How many devices share the queue with the contact at `index`.
    fn siblings(&self, candidate: &proto::ClientCheckpoint, index: usize) -> Result<usize, Error> {
        let Some(person) = person_of(&candidate.pairwise_contacts[index])? else {
            return Ok(1);
        };
        Ok(self
            .person_in(candidate, &PersonId::Account(person))?
            .map_or(1, |person| person.effective_devices().len().max(1)))
    }

    /// Tells each contact and each own device which devices this one rejected,
    /// as fast as the queue empties. Who was told is kept with their chat, so
    /// a crash repeats nothing.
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
        for member in rejected {
            for index in 0..candidate.pairwise_contacts.len() {
                let contact = &candidate.pairwise_contacts[index];
                if contact.relationship != CONTACT
                    || contact.group_id.is_empty()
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

/// Whether the contact at `index` is within its share: a person's devices
/// divide what one contact may have, so eight of them use no more than one.
fn has_room(candidate: &proto::ClientCheckpoint, index: usize, devices: usize) -> bool {
    pending_for(candidate, index).count() < MAX_PENDING_PER_CONTACT / devices
        && pending_for(candidate, index)
            .map(Message::encoded_len)
            .sum::<usize>()
            < MAX_PENDING_BYTES_PER_CONTACT / devices
}

/// What the user did, which their other devices show too. A delivery receipt,
/// typing, and what a device sends on its own are not.
fn is_shared_with_own_devices(application: &proto::DirectApplication) -> bool {
    is_written_by_user(application)
        || matches!(
            application.body,
            Some(proto::direct_application::Body::ReadReceipt(_))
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
