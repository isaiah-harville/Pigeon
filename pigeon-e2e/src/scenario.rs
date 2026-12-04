// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::engine::{Delivery, Notice};

use crate::Peer;

/// Two peers swap cards in person, so their KeyPackages cross, go online,
/// and finish their first exchange: Alice's "first" and Bob's receipt.
pub fn pair(alice: &mut Peer, bob: &mut Peer) {
    alice.add(&bob.card(), true);
    bob.add(&alice.card(), true);
    alice.go_online();
    bob.go_online();
    alice.send("Bob", "first");
    bob.expect("Alice's first message", |n| is_message(n, "Alice", "first"));
    alice.expect("Bob's receipt", |n| *n == delivered("Bob"));
}

pub fn is_message(notice: &Notice, from: &str, text: &str) -> bool {
    *notice
        == Notice::Message {
            from: from.into(),
            text: text.into(),
        }
}

pub fn delivered(to: &str) -> Notice {
    Notice::Delivered { to: to.into() }
}

/// The delivery state of the message `id` in `peer`'s chat with `with`.
pub fn delivery(peer: &Peer, with: &str, id: &str) -> Option<Delivery> {
    peer.history(with)
        .iter()
        .find(|entry| entry.id == id)
        .and_then(|entry| entry.delivery)
}

/// How many times `text` appears in `peer`'s chat with `with`.
pub fn copies(peer: &Peer, with: &str, text: &str) -> usize {
    peer.history(with)
        .iter()
        .filter(|entry| entry.text == text)
        .count()
}
