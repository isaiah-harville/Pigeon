// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How this client stores the persons it knows.

use std::collections::BTreeSet;

use prost::Message;

use crate::Error;
use crate::directory::{
    AccountName, HeldList, LinkedDevices, ListedPerson, MAX_DEVICE_LIST_BYTES,
    MAX_REMEMBERED_DEVICES, MAX_REMOVED, Seniority, SpokenDevices,
};
use crate::identity::MemberId;
use crate::wire::{MEMBER_ID_BYTES, proto};

pub(super) const MAX_BLOCKED_PERSONS: usize = 1024;

/// Writes what `person` became into `stored`, and leaves the rest of it.
pub(super) fn write(stored: &mut proto::StoredPerson, person: &ListedPerson) {
    stored.person_id = person.list.list().account().digest().to_vec();
    stored.signed_list = person.list.signed().to_vec();
    if let Some(linked) = &person.linked {
        let mut former = ids(&stored.former_ids);
        let before = decode(stored).map_or_else(|_| Vec::new(), |before| before.spoken);
        let spoken = before.iter().chain(&person.spoken);
        former.extend(spoken.map(|spoken| spoken.word().by));
        stored.former_ids = former
            .iter()
            .filter(|device| linked.is_removed(device))
            .map(|device| device.as_bytes().to_vec())
            .collect();
        stored.linked_devices = linked.encode();
        stored.linked_version = person.list.list().version();
    }
    write_spoken(stored, person);
    stored.seen_offset = person.seniority.offset;
    stored.seen = person.seniority.seen_to_proto();
    stored.rejections = person.seniority.rejections_to_proto();
}

pub(super) fn write_spoken(stored: &mut proto::StoredPerson, person: &ListedPerson) {
    if let Some(linked) = &person.linked {
        stored.spoken_devices = person
            .spoken
            .iter()
            .map(|spoken| spoken.to_stored(linked).encode_to_vec())
            .collect();
    }
}

pub(super) fn decode(stored: &proto::StoredPerson) -> Result<ListedPerson, Error> {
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

fn ids(stored: &[Vec<u8>]) -> BTreeSet<MemberId> {
    let ids = stored.iter();
    ids.filter_map(|id| MemberId::from_bytes(id).ok()).collect()
}

fn read_spoken(stored: &[Vec<u8>], linked: &LinkedDevices) -> Result<Vec<SpokenDevices>, Error> {
    let read = |encoded: &Vec<u8>| {
        let spoken = proto::SignedLinkedDevices::decode(encoded.as_slice())
            .map_err(|_| Error::Serialization)?;
        SpokenDevices::from_stored(&spoken, linked).map_err(|_| Error::Serialization)
    };
    stored.iter().map(read).collect()
}

pub(in crate::client::transaction) fn are_well_formed(state: &proto::ClientCheckpoint) -> bool {
    let claimed = state
        .pairwise_contacts
        .iter()
        .filter_map(|contact| contact.claimed_account.as_ref());
    let members_are_well_formed =
        |members: &[Vec<u8>]| members.iter().all(|member| member.len() == MEMBER_ID_BYTES);
    state.persons.iter().all(is_well_formed)
        && super::waiting::are_well_formed(state)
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
        && stored.former_ids.len() <= MAX_REMOVED
        && stored
            .former_ids
            .iter()
            .all(|id| id.len() == MEMBER_ID_BYTES)
        && stored.device_words.len() <= super::linked::MAX_DEVICE_WORDS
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
