// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client side of `proto/relay/mailbox-v6/` and `proto/relay/group-v10/`:
//! the frames mailbox protocol 6 and group relay protocol 10 add.

use pigeon_core::wire_proto::OutboundDelivery;
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

use super::wire::{self, ClientFrame, Delivery, ServerFrame};
use super::wire_corpus_tests::{corpus, uncovered};
use crate::group_relay::plan::EffectAction;
use crate::group_relay::wire as group_wire;

const REQUEST_ID: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
const MAILBOX: &str = "mailbox-v6";
const GROUP: &str = "group-v10";

fn sent(message: Message) -> Value {
    let Message::Text(text) = message else {
        unreachable!()
    };
    serde_json::from_str(&text).unwrap()
}

fn expected(protocol: &str, name: &str) -> Value {
    serde_json::from_str(&corpus(protocol, name)).unwrap()
}

fn publish(delivery: Delivery) -> ClientFrame<'static> {
    ClientFrame::Publish {
        recipient: hex::encode([0xcd; 32]),
        ciphertext: "AQID",
        request_id: REQUEST_ID,
        delivery: Some(delivery),
    }
}

#[test]
fn mailbox_v6_frames_match_the_corpus() {
    let client = [
        ("client-hello", ClientFrame::hello()),
        ("client-publish-quiet", publish(Delivery::Quiet)),
        ("client-publish-live", publish(Delivery::Live)),
    ];
    let server = [
        (
            "server-compatible",
            ServerFrame::Compatible {
                protocol_version: 6,
            },
        ),
        (
            "server-signal",
            ServerFrame::Signal {
                ciphertext: "AQID".into(),
            },
        ),
    ];
    let names = client.iter().map(|(name, _)| *name);
    assert!(uncovered(MAILBOX, names.chain(server.iter().map(|(name, _)| *name))).is_empty());
    for (name, frame) in client {
        assert_eq!(sent(frame.to_message()), expected(MAILBOX, name), "{name}");
    }
    for (name, frame) in server {
        let parsed = wire::parse(&Message::Text(corpus(MAILBOX, name)));
        assert_eq!(parsed, Ok(Some(frame)), "{name}");
    }
}

fn append(delivery: OutboundDelivery) -> group_wire::ClientFrame {
    EffectAction::Append {
        ciphertext: vec![1, 2, 3],
        delivery,
    }
    .frame(0, true)
}

#[test]
fn group_v10_frames_match_the_corpus() {
    let client = [
        ("client-hello", group_wire::ClientFrame::hello()),
        ("client-append-quiet", append(OutboundDelivery::Quiet)),
        ("client-signal", append(OutboundDelivery::Live)),
    ];
    let server = [
        (
            "server-compatible",
            group_wire::ServerFrame::Compatible {
                protocol_version: 10,
                relay_version: Some("1.2.3".into()),
            },
        ),
        (
            "server-signal",
            group_wire::ServerFrame::Signal {
                ciphertext: vec![1, 2, 3],
            },
        ),
    ];
    let names = client.iter().map(|(name, _)| *name);
    assert!(uncovered(GROUP, names.chain(server.iter().map(|(name, _)| *name))).is_empty());
    for (name, frame) in client {
        assert_eq!(sent(frame.to_message()), expected(GROUP, name), "{name}");
    }
    for (name, frame) in server {
        let parsed = group_wire::parse(&Message::Text(corpus(GROUP, name)));
        assert_eq!(parsed, Ok(Some(frame)), "{name}");
    }
}

#[test]
fn signals_parse_with_the_same_bounds_as_stored_frames() {
    let oversized = "A".repeat(wire::MAX_CIPHERTEXT_CHARS + 1);
    let frame = serde_json::json!({"type": "signal", "ciphertext": oversized});
    assert!(wire::parse(&Message::Text(frame.to_string())).is_err());
    let undecodable = serde_json::json!({"type": "signal", "ciphertext": "not base64!"});
    assert!(group_wire::parse(&Message::Text(undecodable.to_string())).is_err());
}
