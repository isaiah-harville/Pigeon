// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What waits for a device that cannot take it yet: its chat has not opened,
//! or its relay is behind. A payload is stored once for all the devices that
//! wait for it, and each device's queue only names it.
//!
//! Every queue is bounded. A full one drops its own oldest messages, counts
//! them, and tells the device the number before anything else reaches it, so
//! what is missing shows as a gap.

use std::collections::{HashMap, HashSet};

use prost::Message;
use sha2::{Digest, Sha256};

use super::lists::Notices;
use super::{CopyFor, person_of, sending::device_note};
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::pairwise::{is_written_by_user, pending_for};
use crate::client::{ClientOutput, OutboundItem};
use crate::identity::SecureIdentity;
use crate::storage::StateStore;
use crate::wire::{MAX_PENDING_EFFECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES, proto};

/// Encrypted items one device may have on their way. The rest wait, which
/// costs one name each, so a relay that is down does not use up what all
/// chats share.
const MAX_IN_FLIGHT: usize = 32;
const MAX_IN_FLIGHT_BYTES: usize = 1024 * 1024;
/// What one device may have waiting: 68 messages a day for the 30 days a relay
/// keeps an entry.
pub(in crate::client::transaction) const MAX_WAITING: usize = 2048;
const MAX_WAITING_BYTES: usize = 4 * 1024 * 1024;
const MAX_ALL_WAITING_BYTES: usize = 16 * 1024 * 1024;
const WAITING_ID_BYTES: usize = 16;

pub(super) struct Shared {
    id: Vec<u8>,
    bytes: Vec<u8>,
}

impl Shared {
    pub(super) fn new(payload: &proto::PairwisePayload) -> Self {
        let bytes = payload.encode_to_vec();
        Self {
            id: Sha256::digest(&bytes)[..WAITING_ID_BYTES].to_vec(),
            bytes,
        }
    }
}

/// Whether the device's chat is open, nothing is ahead of a new payload, and
/// there is room for one more on its way.
pub(super) fn is_ready(
    candidate: &proto::ClientCheckpoint,
    output: &ClientOutput,
    index: usize,
) -> bool {
    let contact = &candidate.pairwise_contacts[index];
    contact.queued.is_empty() && contact.missed_messages == 0 && has_room(candidate, output, index)
}

/// Whether the chat is open and one more payload may be on its way. These take
/// at most half of what all chats share. A device with nothing on its way may
/// have one item past that, so those on dead relays do not hold it up.
fn has_room(candidate: &proto::ClientCheckpoint, output: &ClientOutput, index: usize) -> bool {
    let contact = &candidate.pairwise_contacts[index];
    let staged = || output.outbound.iter().map(|item| &item.inner);
    let all = || candidate.pending_outbound.iter().chain(staged());
    let bytes = |items: &mut dyn Iterator<Item = &proto::OutboundItem>| {
        items.map(Message::encoded_len).sum::<usize>()
    };
    let own = || {
        pending_for(candidate, index)
            .chain(staged().filter(|item| item.destination == contact.mailbox_address))
    };
    let quarters = if own().next().is_none() { 3 } else { 2 };
    !contact.group_id.is_empty()
        && own().count() < MAX_IN_FLIGHT
        && all().count() < MAX_PENDING_OUTBOUND_ENTRIES / 4 * quarters
        && bytes(&mut own()) < MAX_IN_FLIGHT_BYTES
        && bytes(&mut all()) < MAX_PENDING_EFFECT_BYTES / 4 * quarters
}

/// Whether `shared` can join the device's queue without dropping anything.
pub(super) fn fits(candidate: &proto::ClientCheckpoint, index: usize, shared: &Shared) -> bool {
    let sizes: HashMap<_, _> = candidate
        .waiting_payloads
        .iter()
        .map(|waiting| (waiting.waiting_id.as_slice(), waiting.payload.len()))
        .collect();
    let queued = &candidate.pairwise_contacts[index].queued;
    let own: usize = queued
        .iter()
        .map(|queued| match queued.waiting_id.as_slice() {
            [] => queued.payload.len(),
            id => sizes.get(id).copied().unwrap_or_default(),
        })
        .sum();
    let stored: usize = sizes.values().sum();
    let added = if sizes.contains_key(shared.id.as_slice()) {
        0
    } else {
        shared.bytes.len()
    };
    queued.len() < MAX_WAITING
        && own + shared.bytes.len() <= MAX_WAITING_BYTES
        && stored + added <= MAX_ALL_WAITING_BYTES
}

/// Whether the item is on its way to the device, or waits for it, already.
pub(super) fn is_queued(candidate: &proto::ClientCheckpoint, index: usize, item_id: &str) -> bool {
    let queued = &candidate.pairwise_contacts[index].queued;
    queued.iter().any(|queued| queued.item_id == item_id)
        || pending_for(candidate, index).any(|item| item.item_id == item_id)
}

/// Puts `shared` at the end of the device's queue, and drops the oldest there
/// until it fits. When nothing it can drop makes room, `shared` is what the
/// device misses.
pub(super) fn wait(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
    item_id: String,
    copy: CopyFor,
    shared: &Shared,
    notices: &mut Notices,
) -> Result<(), Error> {
    let mut missed = 0;
    while !fits(candidate, index, shared) {
        let queued = &mut candidate.pairwise_contacts[index].queued;
        let Some(oldest) = queued
            .iter()
            .position(|queued| !queued.waiting_id.is_empty())
        else {
            missed += u64::from(is_message(&shared.bytes)?);
            return miss(candidate, index, missed, notices);
        };
        let dropped = queued.remove(oldest);
        missed += u64::from(is_message(payload_of(candidate, &dropped)?)?);
        drop_unused(candidate);
    }
    if !candidate
        .waiting_payloads
        .iter()
        .any(|waiting| waiting.waiting_id == shared.id)
    {
        candidate.waiting_payloads.push(proto::WaitingPayload {
            waiting_id: shared.id.clone(),
            payload: shared.bytes.clone(),
        });
    }
    candidate.pairwise_contacts[index]
        .queued
        .push(proto::QueuedPairwisePayload {
            item_id,
            waiting_id: shared.id.clone(),
            conversation_id: copy.conversation_id.to_owned(),
            person_id: copy.person.map_or_else(Vec::new, |person| person.to_vec()),
            ..Default::default()
        });
    miss(candidate, index, missed, notices)
}

/// Counts messages the device will not get. The host hears of it once, until
/// the device has been told.
fn miss(
    candidate: &mut proto::ClientCheckpoint,
    index: usize,
    count: u64,
    notices: &mut Notices,
) -> Result<(), Error> {
    if count == 0 {
        return Ok(());
    }
    let contact = &mut candidate.pairwise_contacts[index];
    let is_first = contact.missed_messages == 0;
    contact.missed_messages = contact.missed_messages.saturating_add(count);
    if is_first {
        let member_id = contact.member_id.clone();
        let person_id = person_of(contact)?.map_or_else(Vec::new, |person| person.to_vec());
        notices.push(
            "missed",
            proto::app_event::Body::DeviceMissedMessages(proto::DeviceMissedMessages {
                member_id,
                person_id,
            }),
        );
    }
    Ok(())
}

/// Whether a user would notice that this payload is gone.
fn is_message(payload: &[u8]) -> Result<bool, Error> {
    Ok(match decode(payload)?.body {
        Some(proto::pairwise_payload::Body::DirectApplication(application)) => {
            is_written_by_user(&application)
        }
        Some(proto::pairwise_payload::Body::DeviceNote(_)) => true,
        _ => false,
    })
}

fn payload_of<'a>(
    candidate: &'a proto::ClientCheckpoint,
    queued: &proto::QueuedPairwisePayload,
) -> Result<&'a [u8], Error> {
    candidate
        .waiting_payloads
        .iter()
        .find(|waiting| waiting.waiting_id == queued.waiting_id)
        .map(|waiting| waiting.payload.as_slice())
        .ok_or(Error::Serialization)
}

fn decode(payload: &[u8]) -> Result<proto::PairwisePayload, Error> {
    proto::PairwisePayload::decode(payload).map_err(|_| Error::Serialization)
}

pub(in crate::client::transaction) fn drop_unused(candidate: &mut proto::ClientCheckpoint) {
    if candidate.waiting_payloads.is_empty() {
        return;
    }
    let named: HashSet<_> = candidate
        .pairwise_contacts
        .iter()
        .flat_map(|contact| &contact.queued)
        .map(|queued| queued.waiting_id.as_slice())
        .collect();
    candidate
        .waiting_payloads
        .retain(|waiting| named.contains(waiting.waiting_id.as_slice()));
}

pub(super) fn are_well_formed(state: &proto::ClientCheckpoint) -> bool {
    let stored: HashSet<_> = state
        .waiting_payloads
        .iter()
        .map(|waiting| waiting.waiting_id.as_slice())
        .collect();
    stored.len() == state.waiting_payloads.len()
        && stored.iter().all(|id| id.len() == WAITING_ID_BYTES)
        && state
            .pairwise_contacts
            .iter()
            .flat_map(|contact| &contact.queued)
            .all(|queued| {
                queued.waiting_id.is_empty()
                    || queued.person_id.len() == 32 && stored.contains(queued.waiting_id.as_slice())
            })
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Encrypts what waited for each device, in order, as far as there is
    /// room. A device that missed messages is told so first.
    pub(super) fn stage_send_waiting(
        &self,
        command_id: &str,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        for index in 0..candidate.pairwise_contacts.len() {
            loop {
                let contact = &candidate.pairwise_contacts[index];
                let next = contact.queued.first().cloned();
                let missed = contact.missed_messages;
                if missed == 0 && next.is_none() || !has_room(candidate, output, index) {
                    break;
                }
                let (item_id, payload) = match next {
                    Some(next) if missed == 0 => {
                        candidate.pairwise_contacts[index].queued.remove(0);
                        let payload = if next.waiting_id.is_empty() {
                            decode(&next.payload)?
                        } else {
                            let person = next.person_id.as_slice();
                            let copy = CopyFor {
                                person: Some(person.try_into().map_err(|_| Error::Serialization)?),
                                conversation_id: &next.conversation_id,
                            };
                            let payload = decode(payload_of(candidate, &next)?)?;
                            super::address(candidate, index, copy, payload)?
                        };
                        (next.item_id, payload)
                    }
                    _ => {
                        candidate.pairwise_contacts[index].missed_messages = 0;
                        let id = format!("{command_id}:missed:{index}");
                        let body = proto::device_note::Body::MissedMessages(missed);
                        let note = device_note(&id, body);
                        let note = super::address(candidate, index, CopyFor::default(), note)?;
                        (id, note)
                    }
                };
                output.outbound.extend(
                    self.stage_addressed_payload(&item_id, index, payload, candidate)?
                        .into_iter()
                        .map(|inner| OutboundItem { inner }),
                );
            }
        }
        Ok(())
    }
}
