// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The group relay payload checks, matching `PigeonCoreOutboundItem.relayAction`
//! in the app's `PigeonCoreWire.swift` and `PigeonWelcomeDrop.swift`.

use pigeon_core::{
    wire_proto as proto, MAX_GROUP_MEMBERS, PROTOCOL_VERSION, SIGNATURE_BYTES,
    SIGNING_PUBLIC_KEY_BYTES,
};
use prost::Message;

use super::{Action, Unroutable};

/// The group relay protocol version registrations and controls carry.
const GROUP_RELAY_VERSION: u32 = 2;
const WELCOME_DROP_VERSION: u32 = 1;

pub(super) fn registration(
    coordination_id: [u8; 32],
    relay_url: &str,
    payload: &[u8],
) -> Result<Action, Unroutable> {
    let registration = proto::GroupRelayRegistration::decode(payload)
        .map_err(|_| Unroutable::Payload("registration does not decode"))?;
    if registration.version != GROUP_RELAY_VERSION {
        return Err(Unroutable::Payload("registration version"));
    }
    if registration.coordination_id != coordination_id {
        return Err(Unroutable::Payload("registration names another group"));
    }
    if registration.signature.len() != SIGNATURE_BYTES
        || registration.permanent_controller_public_key.len() != SIGNING_PUBLIC_KEY_BYTES
    {
        return Err(Unroutable::Payload("registration key or signature length"));
    }
    if registration.capabilities.is_empty() || !capabilities_ok(&registration.capabilities) {
        return Err(Unroutable::Payload("registration capabilities"));
    }
    Ok(Action::GroupRegistration {
        relay_url: relay_url.to_owned(),
        registration,
    })
}

pub(super) fn control(coordination_id: [u8; 32], payload: &[u8]) -> Result<Action, Unroutable> {
    let control = proto::GroupRelayControl::decode(payload)
        .map_err(|_| Unroutable::Payload("control does not decode"))?;
    if control.version != GROUP_RELAY_VERSION {
        return Err(Unroutable::Payload("control version"));
    }
    if control.coordination_id != coordination_id {
        return Err(Unroutable::Payload("control names another group"));
    }
    if control.permanent_controller_public_key.len() != SIGNING_PUBLIC_KEY_BYTES {
        return Err(Unroutable::Payload("control key length"));
    }
    if !capabilities_ok(&control.capabilities) {
        return Err(Unroutable::Payload("control capabilities"));
    }
    Ok(Action::GroupControl(control))
}

/// A coordinator item is an epoch fetch when its payload reads as a valid one,
/// and a commit submission otherwise. The fetch is tried first, as the app does.
pub(super) fn coordinator(coordination_id: [u8; 32], payload: &[u8]) -> Result<Action, Unroutable> {
    if let Ok(fetch) = proto::GroupEpochFetch::decode(payload) {
        if let (PROTOCOL_VERSION, Ok(group_id)) = (
            fetch.version,
            <[u8; 32]>::try_from(fetch.group_id.as_slice()),
        ) {
            if fetch.from_epoch <= fetch.through_epoch {
                return Ok(Action::CoordinatorFetch {
                    coordination_id,
                    group_id,
                    from_epoch: fetch.from_epoch,
                    through_epoch: fetch.through_epoch,
                });
            }
        }
    }
    let submission = proto::GroupCoordinatorSubmission::decode(payload)
        .map_err(|_| Unroutable::Payload("coordinator item does not decode"))?;
    if submission.version != PROTOCOL_VERSION {
        return Err(Unroutable::Payload("submission version"));
    }
    if submission.candidate.is_empty() {
        return Err(Unroutable::Payload("submission has no candidate"));
    }
    Ok(Action::CoordinatorSubmit {
        coordination_id,
        claimed_base_epoch: submission.claimed_base_epoch,
        candidate: submission.candidate,
    })
}

pub(super) fn welcome_deposit(
    coordination_id: [u8; 32],
    payload: &[u8],
) -> Result<Action, Unroutable> {
    let drop = proto::GroupWelcomeDrop::decode(payload)
        .map_err(|_| Unroutable::Payload("welcome drop does not decode"))?;
    if drop.version != WELCOME_DROP_VERSION {
        return Err(Unroutable::Payload("welcome drop version"));
    }
    let locator = <[u8; 32]>::try_from(drop.locator.as_slice())
        .map_err(|_| Unroutable::Payload("welcome drop locator length"))?;
    if drop.welcome.is_empty() {
        return Err(Unroutable::Payload("welcome drop is empty"));
    }
    if drop.readers == 0 || drop.readers as usize > MAX_GROUP_MEMBERS {
        return Err(Unroutable::Payload("welcome drop readers"));
    }
    Ok(Action::WelcomeDeposit {
        coordination_id,
        locator,
        welcome: drop.welcome,
        readers: drop.readers,
    })
}

fn capabilities_ok(capabilities: &[proto::GroupRelayCapability]) -> bool {
    capabilities.iter().all(|capability| {
        capability.capability_id.len() == 32
            && capability.public_key.len() == SIGNING_PUBLIC_KEY_BYTES
    })
}
