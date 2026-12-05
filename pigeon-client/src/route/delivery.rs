// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto::OutboundDelivery;

/// One relay connection, as [`relay_delivery`] sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayLink {
    Closed,
    /// `quiet_and_live` when it negotiated mailbox protocol 6 or group relay
    /// protocol 10.
    Open {
        quiet_and_live: bool,
    },
}

/// What a transport does with one outbound item on one relay (ADR 0012).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayDelivery {
    /// Keep it until a connection opens.
    Wait,
    /// An ordinary entry: stored, and the relay may push.
    Store,
    /// Stored without a push.
    StoreQuietly,
    /// Sent once to the recipient's open connections and never stored: a
    /// mailbox `live` publish or a group `signal`.
    Live,
    /// Done with, unsent: a live item that no open connection can carry is
    /// never held for a later one, so it cannot arrive stale.
    Retire,
}

/// Decides how `delivery` travels over `link`. Call it with the item's
/// `delivery()`, which reads a value this client does not know as
/// `UNSPECIFIED`, so such an item is stored as an ordinary entry.
pub fn relay_delivery(delivery: OutboundDelivery, link: RelayLink) -> RelayDelivery {
    let quiet_and_live = match link {
        RelayLink::Closed if delivery == OutboundDelivery::Live => return RelayDelivery::Retire,
        RelayLink::Closed => return RelayDelivery::Wait,
        RelayLink::Open { quiet_and_live } => quiet_and_live,
    };
    match (delivery, quiet_and_live) {
        (OutboundDelivery::Unspecified, _) | (OutboundDelivery::Quiet, false) => {
            RelayDelivery::Store
        }
        (OutboundDelivery::Quiet, true) => RelayDelivery::StoreQuietly,
        (OutboundDelivery::Live, true) => RelayDelivery::Live,
        (OutboundDelivery::Live, false) => RelayDelivery::Retire,
    }
}
