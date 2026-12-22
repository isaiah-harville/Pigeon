// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

const MAILBOX: [u8; 32] = [7; 32];
const FIRST: &str = "wss://first.relay.example/ws";
const SECOND: &str = "wss://second.relay.example/ws";
const OTHER: &str = "wss://other.relay.example/ws";

fn message(id: &str, relay_url: &str) -> proto::OutboundItem {
    proto::OutboundItem {
        item_id: id.into(),
        relay_url: relay_url.into(),
        ..item(Kind::Pairwise, &MAILBOX, chat_message())
    }
}

fn contact(opened: bool, card_relays: &[&str]) -> PairwiseContact {
    PairwiseContact {
        mailbox_address: MAILBOX.to_vec(),
        opened,
        card_relays: card_relays.iter().map(|url| (*url).to_owned()).collect(),
    }
}

fn relays(
    items: &[proto::OutboundItem],
    contacts: &[PairwiseContact],
) -> Vec<(String, Vec<String>)> {
    pairwise_deliveries(items, contacts)
        .into_iter()
        .map(|delivery| (delivery.item_id, delivery.relays))
        .collect()
}

fn routed(id: &str, relays: &[&str]) -> (String, Vec<String>) {
    (
        id.into(),
        relays.iter().map(|url| (*url).to_owned()).collect(),
    )
}

#[test]
fn an_item_goes_to_every_relay_on_the_contacts_card_once() {
    assert_eq!(
        relays(
            &[message("hello", FIRST)],
            &[contact(true, &[FIRST, SECOND, FIRST])]
        ),
        [routed("hello", &[FIRST, SECOND])]
    );
}

#[test]
fn card_relays_replace_a_core_relay_no_transport_serves() {
    for unusable in ["", "https://first.relay.example/ws", "wss://"] {
        assert_eq!(
            relays(&[message("hello", unusable)], &[contact(true, &[SECOND])]),
            [routed("hello", &[SECOND])],
            "{unusable}"
        );
    }
}

#[test]
fn an_unusable_core_relay_and_no_card_relays_leave_no_relay() {
    assert_eq!(
        relays(&[message("hello", "https://x.example")], &[]),
        [routed("hello", &[])]
    );
}

#[test]
fn an_item_for_an_unknown_mailbox_keeps_the_relay_the_core_named() {
    assert_eq!(
        relays(&[message("hello", FIRST)], &[]),
        [routed("hello", &[FIRST])]
    );
}

#[test]
fn a_card_without_usable_relays_keeps_the_relay_the_core_named() {
    assert_eq!(
        relays(
            &[message("hello", FIRST)],
            &[contact(true, &["https://not.a.relay/ws"])]
        ),
        [routed("hello", &[FIRST])]
    );
}

#[test]
fn a_card_that_only_claims_an_opened_contacts_mailbox_does_not_redirect_mail() {
    assert_eq!(
        relays(
            &[message("hello", FIRST)],
            &[contact(false, &[OTHER]), contact(true, &[FIRST, SECOND])]
        ),
        [routed("hello", &[FIRST, SECOND])]
    );
}

#[test]
fn two_unopened_cards_claiming_one_mailbox_keep_the_relay_the_core_named() {
    assert_eq!(
        relays(
            &[message("hello", FIRST)],
            &[contact(false, &[SECOND]), contact(false, &[OTHER])]
        ),
        [routed("hello", &[FIRST])]
    );
}

#[test]
fn an_unopened_card_routes_its_own_first_contact_to_every_relay_on_it() {
    let key_package = proto::OutboundItem {
        item_id: "key-package".into(),
        ..item(Kind::Pairwise, &MAILBOX, chat_key_package())
    };
    let deliveries = pairwise_deliveries(&[key_package], &[contact(false, &[FIRST, SECOND])]);
    assert_eq!(deliveries[0].relays, [FIRST, SECOND]);
}

/// Versions up to 2.4.0 set `OutboundItem.local_only`, field 6, on items they
/// kept off relays, and a checkpoint can still hold them.
#[test]
fn an_item_an_older_version_kept_off_relays_goes_to_the_contacts_relays() {
    const LOCAL_ONLY: [u8; 2] = [6 << 3, 1];
    let stored = [message("local", FIRST).encode_to_vec(), LOCAL_ONLY.to_vec()].concat();
    let item = proto::OutboundItem::decode(stored.as_slice()).unwrap();

    assert_eq!(
        relays(&[item], &[contact(true, &[SECOND])]),
        [routed("local", &[SECOND])]
    );
}

#[test]
fn group_and_malformed_items_are_left_out_and_order_is_kept() {
    let items = [
        message("b", FIRST),
        item(Kind::GroupMessage, &MAILBOX, vec![1]),
        proto::OutboundItem {
            payload: Vec::new(),
            ..message("empty", FIRST)
        },
        message("a", FIRST),
    ];
    assert_eq!(
        relays(&items, &[]),
        [routed("b", &[FIRST]), routed("a", &[FIRST])]
    );
}

#[test]
fn the_relay_request_id_is_a_digest_of_what_the_relay_stores() {
    let id = relay_request_id(&MAILBOX, &[1, 2, 3]);

    assert_eq!(
        id,
        "3b490c5cc14023041cfe6b23ecb4e1204d2d2805a2d317fb0b4dc01a521bd479"
    );
    assert_eq!(id, relay_request_id(&MAILBOX, &[1, 2, 3]));
    assert_ne!(id, relay_request_id(&MAILBOX, &[1, 2, 4]));
    assert_ne!(id, relay_request_id(&[8; 32], &[1, 2, 3]));
}
