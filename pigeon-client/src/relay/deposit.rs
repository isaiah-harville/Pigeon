// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One deposit on a publish-only connection: how it is published, and how a
//! relay's answer finds it again.

use std::time::Instant;

use super::wire::{ClientFrame, Delivery};
use super::{send, Socket};
use crate::client::Deposit;
use crate::route::RelayDelivery;

/// A deposit handed to a relay's publisher, and when.
pub(super) struct Queued {
    pub(super) deposit: Deposit,
    pub(super) at: Instant,
}

/// Removes the held deposits a relay answered for `request_id` and returns
/// their items.
pub(super) fn take_held(held: &mut Vec<Deposit>, request_id: &str) -> Vec<String> {
    let (answered, kept): (Vec<_>, Vec<_>) = std::mem::take(held)
        .into_iter()
        .partition(|deposit| deposit.request_id == request_id);
    *held = kept;
    answered
        .into_iter()
        .map(|deposit| deposit.item_id)
        .collect()
}

/// One deposit of an item on one relay.
pub(super) fn in_flight_key(deposit: &Deposit) -> (String, String) {
    (deposit.item_id.clone(), deposit.relay_url.clone())
}

/// Publishes `deposit` as `carried` says: an ordinary entry, quietly, or live.
pub(super) async fn publish(
    socket: &mut Socket,
    deposit: &Deposit,
    carried: RelayDelivery,
) -> Result<(), String> {
    let delivery = match carried {
        RelayDelivery::StoreQuietly => Some(Delivery::Quiet),
        RelayDelivery::Live => Some(Delivery::Live),
        RelayDelivery::Store => None,
        RelayDelivery::Wait | RelayDelivery::Retire => return Ok(()),
    };
    let frame = ClientFrame::Publish {
        recipient: hex::encode(deposit.recipient),
        ciphertext: &deposit.frame,
        request_id: &deposit.request_id,
        delivery,
    };
    send(socket, &frame).await
}
