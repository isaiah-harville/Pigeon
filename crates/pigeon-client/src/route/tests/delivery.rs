// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use proto::OutboundDelivery as Delivery;
use RelayDelivery::{Live, Retire, Store, StoreQuietly, Wait};

const CLOSED: RelayLink = RelayLink::Closed;
const OLDER: RelayLink = RelayLink::Open {
    quiet_and_live: false,
};
const CURRENT: RelayLink = RelayLink::Open {
    quiet_and_live: true,
};

#[test]
fn an_ordinary_item_waits_for_a_connection_and_is_stored_on_any() {
    assert_eq!(relay_delivery(Delivery::Unspecified, CLOSED), Wait);
    assert_eq!(relay_delivery(Delivery::Unspecified, OLDER), Store);
    assert_eq!(relay_delivery(Delivery::Unspecified, CURRENT), Store);
}

#[test]
fn a_quiet_item_is_stored_quietly_where_the_relay_can_and_as_an_ordinary_entry_where_not() {
    assert_eq!(relay_delivery(Delivery::Quiet, CLOSED), Wait);
    assert_eq!(relay_delivery(Delivery::Quiet, OLDER), Store);
    assert_eq!(relay_delivery(Delivery::Quiet, CURRENT), StoreQuietly);
}

#[test]
fn a_live_item_goes_out_only_on_an_open_current_connection_and_is_never_held() {
    assert_eq!(relay_delivery(Delivery::Live, CLOSED), Retire);
    assert_eq!(relay_delivery(Delivery::Live, OLDER), Retire);
    assert_eq!(relay_delivery(Delivery::Live, CURRENT), Live);
}

#[test]
fn an_unknown_delivery_value_is_treated_as_an_ordinary_item() {
    let item = proto::OutboundItem {
        delivery: 99,
        ..Default::default()
    };
    assert_eq!(relay_delivery(item.delivery(), CURRENT), Store);
}
