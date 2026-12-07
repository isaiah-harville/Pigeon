// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The routing rules between `pigeon-core` and the transports, as pure
//! functions: data in, data out, no I/O.
//!
//! [`route`] turns one outbound item into the delivery [`Action`] a transport
//! performs, or says why no transport serves it ([`Unroutable`]). An
//! unroutable item stays pending in the core. [`relay_delivery`] says
//! whether an item is stored, stored quietly, sent live, or retired on one
//! relay connection. [`pairwise_deliveries`] picks
//! the relays for every 1:1 item in a snapshot, and [`relay_request_id`]
//! names its relay `publish`. [`inbound`] and
//! [`failure_disposition`] decide whether a relay copy of an inbound frame may
//! be deleted. The iOS app calls these through `pigeon-ffi`.

mod delivery;
mod group;
mod inbound;
mod outbound;
mod pairwise;
#[cfg(test)]
mod tests;

pub use delivery::{relay_delivery, RelayDelivery, RelayLink};
pub use inbound::{failure_disposition, inbound, InboundPairwise};
pub use outbound::route;
pub use pairwise::{pairwise_deliveries, relay_request_id, PairwiseContact, PairwiseDelivery};

use pigeon_core::wire_proto as proto;

/// What the core asks a transport to do with one outbound item.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A 1:1 envelope for a recipient's relay mailbox and nearby links.
    Pairwise(Pairwise),
    /// A group ciphertext appended to the group relay log.
    GroupAppend {
        coordination_id: [u8; 32],
        ciphertext: Vec<u8>,
    },
    /// A group's relay registration. `relay_url` is where a registration for a
    /// coordination id with no open connection is sent.
    GroupRegistration {
        relay_url: String,
        registration: proto::GroupRelayRegistration,
    },
    /// A capability change on the group relay.
    GroupControl(proto::GroupRelayControl),
    /// A commit candidate for the group coordinator.
    CoordinatorSubmit {
        coordination_id: [u8; 32],
        claimed_base_epoch: u64,
        candidate: Vec<u8>,
    },
    /// Coordinator receipts for a range of epochs.
    CoordinatorFetch {
        coordination_id: [u8; 32],
        group_id: [u8; 32],
        from_epoch: u64,
        through_epoch: u64,
    },
    /// A Welcome stored on the group relay for `readers` new members.
    WelcomeDeposit {
        coordination_id: [u8; 32],
        locator: [u8; 32],
        welcome: Vec<u8>,
        readers: u32,
    },
    /// A Welcome drop to fetch, unauthenticated, before this device joins.
    WelcomeFetch {
        relay_url: String,
        locator: [u8; 32],
    },
    /// A sealed group invite envelope for an invite mailbox. `address` is the
    /// mailbox address derived from the item's destination public key.
    InvitePublish {
        relay_url: String,
        address: [u8; 32],
        ciphertext: Vec<u8>,
    },
}

/// A 1:1 envelope and the links it travels over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairwise {
    pub recipient: [u8; 32],
    pub payload: Vec<u8>,
    pub links: PairwiseLinks,
}

/// Which links carry a 1:1 envelope. The relay and nearby legs are
/// independent: a KeyPackage or Welcome opens the chat, so it also goes over
/// nearby links when the host reaches the recipient there.
///
/// `relay_url` is the relay the core chose, or `None` when no 1:1 transport
/// serves it. Either way the relays on the recipient's latest card take its
/// place ([`pairwise_deliveries`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairwiseLinks {
    /// The relay mailbox only.
    Relay { relay_url: Option<String> },
    /// The relay mailbox, plus nearby links when the host reaches the
    /// recipient there.
    RelayAndNearbyIfReachable { relay_url: Option<String> },
    /// Nearby links only: the core marked the item local-only.
    NearbyOnly,
}

/// Why no transport serves an outbound item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unroutable {
    /// `OUTBOUND_KIND_UNSPECIFIED` or a value this client does not know.
    Kind(i32),
    /// A group control addressed to a root key. The core sends it only
    /// inside a 1:1 chat, as a pairwise item, so a host never gets it raw.
    NoTransport(proto::OutboundKind),
    /// The destination is not the length this kind addresses.
    Destination {
        expected: usize,
        actual: usize,
    },
    EmptyPayload,
    /// The relay URL is not one this kind may be sent to.
    RelayUrl,
    /// The payload did not decode or failed this kind's checks.
    Payload(&'static str),
}

/// Whether a transport may delete the relay copy of an inbound frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Durably applied (or permanently unusable): delete it from the relay.
    Consumed,
    /// A local failure that may clear: keep the relay copy for redelivery.
    Retry,
}
