// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The client side of the golden mailbox frames in `proto/relay/mailbox-v5/`,
//! which the relay and the app test against too.

use std::collections::BTreeSet;
use std::path::PathBuf;

use pigeon_core::{Signature, SigningPublicKey, SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

use super::wire::{parse, ClientFrame, ServerFrame};

const REQUEST_ID: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
const ENVELOPE_ID: &str = "0123456789abcdef0123456789abcdef";

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../proto/relay/mailbox-v5")
}

fn corpus(name: &str) -> String {
    let path = corpus_dir().join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn client_frames() -> Vec<(&'static str, ClientFrame<'static>)> {
    let public_key = SigningPublicKey::from_bytes(&[0x07; SIGNING_PUBLIC_KEY_BYTES]).unwrap();
    let signature = Signature::from_bytes(&[0x08; SIGNATURE_BYTES]).unwrap();
    vec![
        ("client-hello", ClientFrame::hello()),
        ("client-subscribe", ClientFrame::subscribe(&[0xab; 32])),
        ("client-auth", ClientFrame::auth(&public_key, &signature)),
        ("client-ack", ClientFrame::Ack { id: ENVELOPE_ID }),
        (
            "client-publish",
            ClientFrame::Publish {
                recipient: hex::encode([0xcd; 32]),
                ciphertext: "AQID",
                request_id: REQUEST_ID,
            },
        ),
    ]
}

fn server_frames() -> Vec<(&'static str, ServerFrame)> {
    vec![
        (
            "server-compatible",
            ServerFrame::Compatible {
                protocol_version: 5,
            },
        ),
        (
            "server-incompatible",
            ServerFrame::Incompatible {
                min_protocol_version: 6,
                max_protocol_version: 7,
            },
        ),
        (
            "server-challenge",
            ServerFrame::Challenge { nonce: [0x09; 32] },
        ),
        (
            "server-envelope",
            ServerFrame::Envelope {
                id: ENVELOPE_ID.into(),
                ciphertext: "AQID".into(),
            },
        ),
        (
            "server-published",
            ServerFrame::Published {
                request_id: Some(REQUEST_ID.into()),
            },
        ),
        ("server-ok", ServerFrame::Ok {}),
        (
            "server-error",
            ServerFrame::Error {
                message: "rate limited".into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
    ]
}

#[test]
fn the_client_covers_every_mailbox_frame_but_invites_and_push() {
    let corpus: BTreeSet<String> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            path.file_stem().unwrap().to_str().unwrap().to_owned()
        })
        .collect();
    let covered: BTreeSet<String> = client_frames()
        .into_iter()
        .map(|(name, _)| name)
        .chain(server_frames().into_iter().map(|(name, _)| name))
        .map(String::from)
        .collect();
    let not_sent = [
        "client-invite_publish",
        "client-invite_subscribe",
        "client-register_push",
        "client-unregister_push",
    ];
    assert_eq!(
        corpus
            .difference(&covered)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        not_sent
    );
}

#[test]
fn client_frames_serialize_to_the_corpus() {
    for (name, frame) in client_frames() {
        let Message::Text(text) = frame.to_message() else {
            unreachable!()
        };
        let sent: Value = serde_json::from_str(&text).unwrap();
        let expected: Value = serde_json::from_str(&corpus(name)).unwrap();
        assert_eq!(sent, expected, "{name}");
    }
}

#[test]
fn corpus_server_frames_parse_to_their_frames() {
    for (name, expected) in server_frames() {
        let parsed = parse(&Message::Text(corpus(name)));
        assert_eq!(parsed, Ok(Some(expected)), "{name}");
    }
}
