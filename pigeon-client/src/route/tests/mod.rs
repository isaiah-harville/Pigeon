// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

mod delivery;
mod group;
mod inbound;
mod outbound;
mod pairwise;

use pigeon_core::{wire_proto as proto, SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
use prost::Message;

pub(super) use super::*;
pub(super) use proto::OutboundKind as Kind;

pub(super) const RELAY: &str = "wss://relay.example/ws";
pub(super) const ID: [u8; 32] = [3; 32];

pub(super) fn item(kind: Kind, destination: &[u8], payload: Vec<u8>) -> proto::OutboundItem {
    proto::OutboundItem {
        item_id: "item".into(),
        kind: kind as i32,
        relay_url: RELAY.into(),
        destination: destination.to_vec(),
        payload,
        local_only: false,
        ..Default::default()
    }
}

pub(super) fn key() -> Vec<u8> {
    vec![7; SIGNING_PUBLIC_KEY_BYTES]
}

pub(super) fn capability() -> proto::GroupRelayCapability {
    proto::GroupRelayCapability {
        public_key: key(),
        can_append: true,
        can_read: true,
        can_control: false,
        capability_id: vec![9; 32],
    }
}

pub(super) fn registration() -> proto::GroupRelayRegistration {
    proto::GroupRelayRegistration {
        version: 2,
        coordination_id: ID.to_vec(),
        capabilities: vec![capability()],
        signature: vec![1; SIGNATURE_BYTES],
        authorization_generation: 4,
        permanent_controller_public_key: key(),
    }
}

pub(super) fn control() -> proto::GroupRelayControl {
    proto::GroupRelayControl {
        version: 2,
        coordination_id: ID.to_vec(),
        kind: proto::GroupRelayControlKind::Grant as i32,
        public_key: key(),
        capabilities: Vec::new(),
        expected_generation: 1,
        new_generation: 2,
        permanent_controller_public_key: key(),
    }
}

pub(super) fn epoch_fetch() -> proto::GroupEpochFetch {
    proto::GroupEpochFetch {
        version: 2,
        group_id: vec![5; 32],
        from_epoch: 3,
        through_epoch: 6,
    }
}

pub(super) fn submission() -> proto::GroupCoordinatorSubmission {
    proto::GroupCoordinatorSubmission {
        version: 2,
        claimed_base_epoch: 8,
        candidate: vec![0xC0; 12],
    }
}

pub(super) fn welcome_drop() -> proto::GroupWelcomeDrop {
    proto::GroupWelcomeDrop {
        version: 1,
        locator: vec![6; 32],
        welcome: vec![0xEE; 40],
        readers: 3,
    }
}

pub(super) fn pairwise_envelope(body: proto::pairwise_envelope::Body) -> Vec<u8> {
    proto::PairwiseEnvelope {
        version: 2,
        body: Some(body),
    }
    .encode_to_vec()
}

pub(super) fn chat_message() -> Vec<u8> {
    pairwise_envelope(proto::pairwise_envelope::Body::Message(vec![1; 16]))
}

pub(super) fn chat_welcome() -> Vec<u8> {
    pairwise_envelope(proto::pairwise_envelope::Body::Welcome(vec![2; 16]))
}

pub(super) fn chat_key_package() -> Vec<u8> {
    pairwise_envelope(proto::pairwise_envelope::Body::KeyPackage(
        proto::PairwiseKeyPackage::default(),
    ))
}
