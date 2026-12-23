// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::event::EventBody;

use crate::Peer;

/// How far one of a peer's own messages got, as its host recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Delivered,
}

/// Two peers swap cards in person, so their KeyPackages cross, go online,
/// and finish their first exchange: Alice's "first" and Bob's receipt.
pub fn pair(alice: &mut Peer, bob: &mut Peer) {
    alice.add(&bob.card(), true);
    bob.add(&alice.card(), true);
    alice.go_online();
    bob.go_online();
    alice.send("Bob", "first");
    bob.expect("Alice's first message", |b| is_message(b, "Alice", "first"));
    alice.expect("Bob's receipt", |b| is_delivered(b, "Bob"));
}

/// `one`, already online, and `other` swap cards in person and finish a first
/// exchange.
pub fn befriend(one: &mut Peer, other: &mut Peer) {
    let (from, to) = (one.name().to_owned(), other.name().to_owned());
    one.add(&other.card(), true);
    other.add(&one.card(), true);
    other.go_online();
    one.send(&to, "first");
    other.expect("the first message", |b| is_message(b, &from, "first"));
    one.expect("the receipt", |b| is_delivered(b, &to));
}

pub fn is_message(body: &EventBody, from: &str, text: &str) -> bool {
    matches!(body, EventBody::Message { from: sender, text: said, .. }
        if sender.name == from && said == text)
}

pub fn is_delivered(body: &EventBody, to: &str) -> bool {
    matches!(body, EventBody::Delivered { to: recipient, .. } if recipient.name == to)
}

/// The furthest the message `id` got, from the events `peer`'s host recorded.
pub fn delivery(peer: &mut Peer, id: &str) -> Option<Delivery> {
    delivery_in(peer.recorded(), id)
}

/// How many copies of `text` from `from` `peer`'s host recorded.
pub fn copies(peer: &mut Peer, from: &str, text: &str) -> usize {
    peer.recorded()
        .iter()
        .filter(|event| is_message(&event.body, from, text))
        .count()
}

fn delivery_in(events: &[pigeon_client::event::Event], id: &str) -> Option<Delivery> {
    let mut furthest = None;
    for event in events {
        match &event.body {
            EventBody::Delivered { message_id, .. } if message_id == id => {
                return Some(Delivery::Delivered);
            }
            EventBody::Sent { message_id } if message_id == id => furthest = Some(Delivery::Sent),
            _ => {}
        }
    }
    furthest
}

/// Waits until every text in `texts` from `from` is recorded.
pub fn wait_for_texts(peer: &mut Peer, from: &str, texts: &[String]) {
    peer.wait_until_recorded("every message arrived", |events| {
        texts.iter().all(|text| {
            events
                .iter()
                .any(|event| is_message(&event.body, from, text))
        })
    });
}

/// Waits until every message `peer` sent to `to` has its receipt.
pub fn wait_until_all_delivered(peer: &mut Peer, to: &str) {
    let ids = peer.sent_to(to);
    peer.wait_until_recorded("a receipt for every message", |events| {
        ids.iter()
            .all(|id| delivery_in(events, id) == Some(Delivery::Delivered))
    });
}

/// Waits until the message `id` has its receipt.
pub fn wait_until_delivered(peer: &mut Peer, id: &str) {
    peer.wait_until_recorded("the receipt", |events| {
        delivery_in(events, id) == Some(Delivery::Delivered)
    });
}
