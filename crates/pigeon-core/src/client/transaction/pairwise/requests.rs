// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! People this user does not know yet, who arrive as incoming message requests.

use super::contacts::{forget_contact, retire_evicted_peer, take_retired_floor};
use crate::Error;
use crate::client::transaction::limits::REQUESTS_FULL;
use crate::identity::MemberId;
use crate::wire::{MAX_INCOMING_MESSAGE_REQUESTS, MAX_PENDING_OUTBOUND_ENTRIES, proto};

/// Adds `member` as an incoming request and returns its index. The user sees a
/// request only once its introduction arrives, so when the list is full, the
/// request that has waited longest without one makes room, one with nothing
/// held first.
pub(super) fn admit_requester(
    member: MemberId,
    request: &proto::PairwiseKeyPackage,
    candidate: &mut proto::ClientCheckpoint,
) -> Result<usize, Error> {
    let incoming = candidate
        .pairwise_contacts
        .iter()
        .filter(|contact| is_request(contact))
        .count();
    if incoming >= MAX_INCOMING_MESSAGE_REQUESTS
        || candidate.pairwise_contacts.len() >= MAX_PENDING_OUTBOUND_ENTRIES
    {
        let contacts = &candidate.pairwise_contacts;
        let is_silent = |contact: &proto::StoredPairwiseContact| {
            is_request(contact) && !contact.introduction_received
        };
        let silent = contacts
            .iter()
            .position(|contact| is_silent(contact) && contact.held_payloads.is_empty())
            .or_else(|| contacts.iter().position(is_silent))
            .ok_or(REQUESTS_FULL)?;
        let evicted = forget_contact(candidate, silent)?;
        retire_evicted_peer(candidate, evicted);
    }
    let key_package_floor = take_retired_floor(candidate, member);
    candidate
        .pairwise_contacts
        .push(proto::StoredPairwiseContact {
            member_id: member.as_bytes().to_vec(),
            relay_url: request.relay_urls.first().cloned().unwrap_or_default(),
            relationship: proto::PairwiseRelationship::IncomingRequest as i32,
            key_package_floor,
            ..Default::default()
        });
    Ok(candidate.pairwise_contacts.len() - 1)
}

fn is_request(contact: &proto::StoredPairwiseContact) -> bool {
    contact.relationship == proto::PairwiseRelationship::IncomingRequest as i32
}
