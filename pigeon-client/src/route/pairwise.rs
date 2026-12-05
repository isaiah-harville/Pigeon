// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;

use pigeon_core::wire_proto as proto;

use super::{route, Action, Pairwise, PairwiseLinks};
use crate::card;

/// A 1:1 contact the core knows, as routing sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairwiseContact {
    /// The mailbox the core delivers this contact's chat objects to.
    pub mailbox_address: Vec<u8>,
    /// The core holds the contact's root identity, so the mailbox is
    /// authenticated. Before that it is only what their card claims.
    pub opened: bool,
    /// The relays on the contact's latest card; empty for a member who is not
    /// a contact.
    pub card_relays: Vec<String>,
}

/// One 1:1 item and the relays it is deposited on. `relays` is empty when no
/// relay serves it; it then travels only over the nearby links its
/// [`PairwiseLinks`] name, or stays pending in the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairwiseDelivery {
    pub item_id: String,
    pub pairwise: Pairwise,
    pub relays: Vec<String>,
}

/// Every routable 1:1 item in `items`, in the core's order, with its relays.
///
/// An item goes to every relay on its recipient's latest card, so one relay
/// being down does not hold it, and a relay URL the core chose but no 1:1
/// transport serves does not drop it. An item for a mailbox no card names
/// keeps the relay the core chose. Local-only items never reach a relay.
pub fn pairwise_deliveries(
    items: &[proto::OutboundItem],
    contacts: &[PairwiseContact],
) -> Vec<PairwiseDelivery> {
    let advertised = advertised_relays(contacts);
    items
        .iter()
        .filter_map(|item| match route(item) {
            Ok(Action::Pairwise(pairwise)) => {
                let relays = relays(&pairwise, &advertised);
                Some(PairwiseDelivery {
                    item_id: item.item_id.clone(),
                    pairwise,
                    relays,
                })
            }
            _ => None,
        })
        .collect()
}

fn relays(pairwise: &Pairwise, advertised: &HashMap<[u8; 32], Vec<String>>) -> Vec<String> {
    let core = match &pairwise.links {
        PairwiseLinks::NearbyOnly => return Vec::new(),
        PairwiseLinks::Relay { relay_url }
        | PairwiseLinks::RelayAndNearbyIfReachable { relay_url } => relay_url,
    };
    match advertised.get(&pairwise.recipient) {
        Some(card) if !card.is_empty() => card.clone(),
        _ => core.iter().cloned().collect(),
    }
}

/// The usable relays on each contact's latest card, keyed by the mailbox the
/// core delivers that contact's chat objects to. Before the chat opens that
/// is the mailbox on the card, which nothing has authenticated yet, so a card
/// that claims a mailbox an opened chat owns, or that a second unopened card
/// also claims, is left out and cannot redirect that mailbox's mail.
fn advertised_relays(contacts: &[PairwiseContact]) -> HashMap<[u8; 32], Vec<String>> {
    let mut authenticated = HashMap::new();
    let mut claimed: HashMap<[u8; 32], Option<Vec<String>>> = HashMap::new();
    for contact in contacts {
        let Ok(address) = <[u8; 32]>::try_from(contact.mailbox_address.as_slice()) else {
            continue;
        };
        let mut relays: Vec<String> = Vec::new();
        for url in &contact.card_relays {
            if card::is_valid_relay_url(url) && !relays.contains(url) {
                relays.push(url.clone());
            }
        }
        if contact.opened {
            authenticated.insert(address, relays);
        } else {
            claimed
                .entry(address)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(relays));
        }
    }
    for (address, relays) in claimed {
        if let Some(relays) = relays {
            authenticated.entry(address).or_insert(relays);
        }
    }
    authenticated
}
