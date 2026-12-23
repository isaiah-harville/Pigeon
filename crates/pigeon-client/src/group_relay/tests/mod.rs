// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

mod admission;
mod connection;
mod former;
mod live;
mod plan;
mod session;
mod wire;

use pigeon_core::{SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, wire_proto as proto};

use super::plan::{Effect, EffectAction, Pending, Target};
use crate::route::Action;

const RELAY: &str = "wss://relay.example/ws";

fn capability(public_key: u8, capability_id: u8) -> proto::GroupRelayCapability {
    proto::GroupRelayCapability {
        public_key: vec![public_key; SIGNING_PUBLIC_KEY_BYTES],
        can_append: true,
        can_read: true,
        can_control: true,
        capability_id: vec![capability_id; 32],
    }
}

/// A group this device belongs to, authenticating with key `key` as
/// capability `capability_id`.
fn group(id: u8, coordination_id: u8, key: u8, capability_id: u8) -> proto::GroupState {
    proto::GroupState {
        group_id: vec![id; 32],
        name: "Birds".into(),
        relay_url: RELAY.into(),
        coordination_id: vec![coordination_id; 32],
        capability_public_key: vec![key; SIGNING_PUBLIC_KEY_BYTES],
        capability_id: vec![capability_id; 32],
        ..Default::default()
    }
}

fn target(id: u8, coordination_id: u8, key: u8, capability_id: u8) -> Target {
    Target::of(&group(id, coordination_id, key, capability_id)).unwrap()
}

fn registration(
    coordination_id: u8,
    capabilities: Vec<proto::GroupRelayCapability>,
) -> proto::GroupRelayRegistration {
    proto::GroupRelayRegistration {
        version: 2,
        coordination_id: vec![coordination_id; 32],
        capabilities,
        signature: vec![8; SIGNATURE_BYTES],
        authorization_generation: 3,
        permanent_controller_public_key: vec![7; SIGNING_PUBLIC_KEY_BYTES],
    }
}

fn pending_registration(
    item: &str,
    relay_url: &str,
    registration: proto::GroupRelayRegistration,
) -> Pending {
    Pending::of(
        item.into(),
        proto::OutboundDelivery::Unspecified,
        Action::GroupRegistration {
            relay_url: relay_url.into(),
            registration,
        },
    )
    .unwrap()
}

fn pending_append(item: &str, coordination_id: u8) -> Pending {
    Pending::of(
        item.into(),
        proto::OutboundDelivery::Unspecified,
        Action::GroupAppend {
            coordination_id: [coordination_id; 32],
            ciphertext: item.as_bytes().to_vec(),
        },
    )
    .unwrap()
}

fn append(item: &str) -> Effect {
    Effect {
        id: item.into(),
        action: EffectAction::Append {
            ciphertext: item.as_bytes().to_vec(),
            delivery: proto::OutboundDelivery::Unspecified,
        },
    }
}

fn register(item: &str, coordination_id: u8) -> Effect {
    Effect {
        id: item.into(),
        action: EffectAction::Register(registration(coordination_id, vec![capability(1, 1)])),
    }
}
