// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! `pigeon_client::route::pairwise_deliveries` for the app, so it picks the
//! relays and nearby leg of each 1:1 item by the same rules as the terminal
//! client and the SDK.

use pigeon_client::route::{self, PairwiseContact};
use pigeon_core::wire_proto as proto;

use crate::route::RoutedPairwiseLinks;

/// An outbound item as the core's snapshot holds it.
#[derive(Debug, uniffi::Record)]
pub struct RoutedPairwiseItem {
    pub id: String,
    pub kind: i32,
    pub relay_url: String,
    pub destination: Vec<u8>,
    pub payload: Vec<u8>,
    pub local_only: bool,
}

/// Mirrors [`pigeon_client::route::PairwiseContact`].
#[derive(Debug, uniffi::Record)]
pub struct RoutedPairwiseContact {
    pub mailbox_address: Vec<u8>,
    pub opened: bool,
    pub card_relays: Vec<String>,
}

/// Mirrors [`pigeon_client::route::PairwiseDelivery`]. `relays` is empty when
/// no relay serves the item.
#[derive(Debug, PartialEq, uniffi::Record)]
pub struct RoutedPairwiseDelivery {
    pub id: String,
    pub recipient: Vec<u8>,
    pub payload: Vec<u8>,
    pub links: RoutedPairwiseLinks,
    pub relays: Vec<String>,
}

/// Every routable 1:1 item in `items`, in order, with its relays and links.
/// Items of other kinds and malformed 1:1 items are left out.
#[uniffi::export]
pub fn route_pairwise_items(
    items: Vec<RoutedPairwiseItem>,
    contacts: Vec<RoutedPairwiseContact>,
) -> Vec<RoutedPairwiseDelivery> {
    let items: Vec<_> = items
        .into_iter()
        .map(|item| proto::OutboundItem {
            item_id: item.id,
            kind: item.kind,
            relay_url: item.relay_url,
            destination: item.destination,
            payload: item.payload,
            local_only: item.local_only,
            ..Default::default()
        })
        .collect();
    let contacts: Vec<_> = contacts
        .into_iter()
        .map(|contact| PairwiseContact {
            mailbox_address: contact.mailbox_address,
            opened: contact.opened,
            card_relays: contact.card_relays,
        })
        .collect();
    route::pairwise_deliveries(&items, &contacts)
        .into_iter()
        .map(|delivery| RoutedPairwiseDelivery {
            id: delivery.item_id,
            recipient: delivery.pairwise.recipient.to_vec(),
            payload: delivery.pairwise.payload,
            links: delivery.pairwise.links.into(),
            relays: delivery.relays,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAILBOX: [u8; 32] = [7; 32];

    fn message(relay_url: &str, local_only: bool) -> RoutedPairwiseItem {
        RoutedPairwiseItem {
            id: "hello".into(),
            kind: proto::OutboundKind::Pairwise as i32,
            relay_url: relay_url.into(),
            destination: MAILBOX.to_vec(),
            payload: vec![1],
            local_only,
        }
    }

    fn card(relays: &[&str]) -> Vec<RoutedPairwiseContact> {
        vec![RoutedPairwiseContact {
            mailbox_address: MAILBOX.to_vec(),
            opened: true,
            card_relays: relays.iter().map(|url| (*url).to_owned()).collect(),
        }]
    }

    #[test]
    fn a_one_to_one_item_reaches_the_app_with_its_card_relays() {
        assert_eq!(
            route_pairwise_items(
                vec![message("https://unusable.example/ws", false)],
                card(&["wss://card.example/ws"])
            ),
            [RoutedPairwiseDelivery {
                id: "hello".into(),
                recipient: MAILBOX.to_vec(),
                payload: vec![1],
                links: RoutedPairwiseLinks::Relay { relay_url: None },
                relays: vec!["wss://card.example/ws".into()],
            }]
        );
    }

    #[test]
    fn a_local_only_item_reaches_the_app_with_no_relays() {
        let routed = route_pairwise_items(
            vec![message("wss://core.example/ws", true)],
            card(&["wss://card.example/ws"]),
        );
        assert_eq!(routed[0].links, RoutedPairwiseLinks::NearbyOnly);
        assert!(routed[0].relays.is_empty());
    }

    #[test]
    fn items_of_other_kinds_are_left_out() {
        let mut group = message("wss://core.example/ws", false);
        group.kind = proto::OutboundKind::GroupMessage as i32;
        assert!(route_pairwise_items(vec![group], Vec::new()).is_empty());
    }
}
