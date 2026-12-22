// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The capability challenge: `authenticate` names a capability and gets a
//! nonce, `auth` signs it. A current capability is answered `ok`; a replaced
//! one within its bounds is answered `replaced` and may then only read the
//! coordinator log.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;

use super::delivery::{capacity_error, generic_error, remove_subscriber};
use super::ConnectionState;
use crate::clock::now;
use crate::group::protocol::{decode_group_capability, verify_challenge, GroupServerMsg};
use crate::group::store::{GroupCapability, StoreError};
use crate::group::Subscriber;
use crate::socket::outbound::Outbox;

/// A challenge sent and not yet answered.
pub(super) type Pending = Option<(GroupCapability, [u8; 32])>;

pub(super) fn challenge(
    state: &ConnectionState,
    pending: &mut Pending,
    coordination_id: &str,
    capability_id: &str,
) -> GroupServerMsg {
    let capability = decode_group_capability(coordination_id, capability_id)
        .ok()
        .and_then(|(coordination_id, capability_id)| {
            state.service.store.lock().unwrap().resolve_capability(
                coordination_id,
                capability_id,
                now(),
            )
        });
    let Some(capability) = capability else {
        return generic_error();
    };
    let mut nonce = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut nonce);
    *pending = Some((capability, nonce));
    GroupServerMsg::Challenge {
        nonce: B64.encode(nonce),
    }
}

pub(super) fn answer(
    state: &ConnectionState,
    connection_id: u64,
    outbox: &Outbox,
    pending: &mut Pending,
    authenticated: &mut Option<GroupCapability>,
    signature: &str,
    signals: bool,
) -> GroupServerMsg {
    let Some((capability, nonce)) = pending.take() else {
        return generic_error();
    };
    if !verify_challenge(&capability, &nonce, signature) {
        return generic_error();
    }
    let replaced = {
        let mut store = state.service.store.lock().unwrap();
        let now = now();
        if let Err(error) = store.activate(&capability, now) {
            return if error == StoreError::AtCapacity {
                capacity_error()
            } else {
                generic_error()
            };
        }
        let replaced = store.is_replaced(&capability, now);
        if !replaced {
            store.touch(capability.coordination_id, now);
        }
        replaced
    };
    remove_subscriber(state, authenticated.as_ref(), connection_id);
    if state.service.store.lock().unwrap().can_read(&capability) {
        state
            .service
            .subscribers
            .lock()
            .unwrap()
            .entry(capability.coordination_id)
            .or_default()
            .push(Subscriber {
                connection_id,
                capability: capability.clone(),
                outbox: outbox.clone(),
                signals,
            });
    }
    *authenticated = Some(capability);
    if replaced {
        GroupServerMsg::Replaced
    } else {
        GroupServerMsg::Ok
    }
}
