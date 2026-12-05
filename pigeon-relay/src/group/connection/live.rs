// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Group items: `append` stores an entry and wakes the group's readers, and
//! pushes unless it is quiet; `signal` (protocol 10) reaches the group's
//! other open protocol 10 readers and nothing else.

use std::time::Instant;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

use super::delivery::{generic_error, push_scope, wake_readers};
use super::ConnectionState;
use crate::clock::now;
use crate::group::protocol::GroupServerMsg;
use crate::group::store::GroupCapability;
use crate::push;
use crate::signal::SignalBudget;

pub(super) fn protocol_10_required() -> GroupServerMsg {
    GroupServerMsg::Error {
        message: "quiet and signal require group relay protocol 10".into(),
    }
}

pub(super) fn append(
    state: &ConnectionState,
    capability: &GroupCapability,
    ciphertext: &str,
    quiet: bool,
) -> GroupServerMsg {
    let stored = B64.decode(ciphertext).ok().and_then(|ciphertext| {
        state
            .service
            .store
            .lock()
            .unwrap()
            .append(capability, ciphertext, now())
            .ok()
    });
    let Some(receipt) = stored else {
        return generic_error();
    };
    wake_readers(state, capability.coordination_id);
    if !quiet {
        for reader_key in state
            .service
            .store
            .lock()
            .unwrap()
            .reader_keys(&capability.coordination_id)
        {
            push::notify_deposit(
                state.push.clone(),
                push_scope(capability.coordination_id, reader_key),
            );
        }
    }
    GroupServerMsg::Appended {
        sequence: receipt.sequence,
    }
}

/// Answers `ok` whether or not any reader was connected, so the sender learns
/// nothing about who is online.
pub(super) fn signal(
    state: &ConnectionState,
    connection_id: u64,
    capability: Option<&GroupCapability>,
    budget: &mut SignalBudget,
    ciphertext: &str,
) -> GroupServerMsg {
    let store = state.service.store.lock().unwrap();
    let Some(capability) = capability.filter(|capability| store.can_append(capability)) else {
        return generic_error();
    };
    if !budget.admit(Instant::now()) {
        return GroupServerMsg::Error {
            message: "signal rate exceeded".into(),
        };
    }
    let bytes = match B64.decode(ciphertext) {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= store.config().max_entry_bytes => bytes,
        _ => return generic_error(),
    };
    let frame = GroupServerMsg::Signal {
        ciphertext: B64.encode(bytes),
    };
    if let Some(subscribers) = state
        .service
        .subscribers
        .lock()
        .unwrap()
        .get_mut(&capability.coordination_id)
    {
        subscribers.retain(|subscriber| {
            let reaches = subscriber.signals
                && subscriber.connection_id != connection_id
                && store.can_read(&subscriber.capability);
            !reaches || subscriber.tx.try_send(frame.clone()).is_ok() || !subscriber.tx.is_closed()
        });
    }
    GroupServerMsg::Ok
}
