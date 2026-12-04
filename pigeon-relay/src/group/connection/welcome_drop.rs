// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

use super::delivery::{capacity_error, generic_error};
use super::ConnectionState;
use crate::clock::now;
use crate::group::protocol::{GroupServerMsg, WELCOME_DROP_PROTOCOL_VERSION};
use crate::group::store::GroupCapability;
use crate::welcome::DepositError;

/// Fetches one connection may make, so a socket cannot pull many 4 MiB drops.
const MAX_FETCHES_PER_CONNECTION: usize = 4;

#[derive(Default)]
pub(super) struct WelcomeFetches(usize);

pub(super) fn deposit(
    state: &ConnectionState,
    version: u32,
    capability: Option<&GroupCapability>,
    locator: &str,
    welcome: &str,
    readers: u32,
) -> GroupServerMsg {
    let Some(capability) = capability.filter(|_| version >= WELCOME_DROP_PROTOCOL_VERSION) else {
        return generic_error();
    };
    if !state.service.store.lock().unwrap().can_append(capability) {
        return generic_error();
    }
    let (Some(locator), Ok(welcome)) = (decode_locator(locator), B64.decode(welcome)) else {
        return generic_error();
    };
    match state.welcome.deposit(
        capability.coordination_id,
        locator,
        &welcome,
        readers,
        now(),
    ) {
        Ok(()) => GroupServerMsg::WelcomeDeposited {
            locator: hex::encode(locator),
        },
        Err(DepositError::AtCapacity) => capacity_error(),
        Err(DepositError::Rejected) => generic_error(),
    }
}

/// Needs no authentication: a joiner is not a member yet, and holding the
/// locator is the authorization.
pub(super) fn fetch(
    state: &ConnectionState,
    version: u32,
    fetches: &mut WelcomeFetches,
    locator: &str,
) -> GroupServerMsg {
    if version < WELCOME_DROP_PROTOCOL_VERSION || fetches.0 >= MAX_FETCHES_PER_CONNECTION {
        return generic_error();
    }
    fetches.0 += 1;
    let Some(locator) = decode_locator(locator) else {
        return generic_error();
    };
    match state.welcome.fetch(locator, now()) {
        Some(welcome) => GroupServerMsg::WelcomeDrop {
            locator: hex::encode(locator),
            welcome: B64.encode(welcome),
        },
        None => GroupServerMsg::WelcomeMissing {
            locator: hex::encode(locator),
        },
    }
}

fn decode_locator(encoded: &str) -> Option<[u8; 32]> {
    hex::decode(encoded).ok()?.try_into().ok()
}
