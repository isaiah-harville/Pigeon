// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use crate::corpus::{
    assert_covers, frames, hex_of, nonce, public_key, push_token, signature, CIPHERTEXT,
    ENVELOPE_ID, RELAY_VERSION, REQUEST_ID, TIMESTAMP,
};

use super::{ClientMsg, ServerMsg};

const PROTOCOL: &str = "mailbox-v5";

fn client_frames() -> Vec<(&'static str, ClientMsg)> {
    vec![
        (
            "client-hello",
            ClientMsg::Hello {
                min_protocol_version: 5,
                max_protocol_version: 5,
            },
        ),
        (
            "client-publish",
            ClientMsg::Publish {
                recipient: hex_of(0xcd, 32),
                ciphertext: CIPHERTEXT.into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
        (
            "client-invite_publish",
            ClientMsg::InvitePublish {
                recipient: hex_of(0xcd, 32),
                ciphertext: CIPHERTEXT.into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
        (
            "client-subscribe",
            ClientMsg::Subscribe {
                mailbox: hex_of(0xab, 32),
            },
        ),
        (
            "client-invite_subscribe",
            ClientMsg::InviteSubscribe {
                mailbox: hex_of(0xab, 32),
            },
        ),
        (
            "client-auth",
            ClientMsg::Auth {
                public_key: public_key(),
                signature: signature(),
            },
        ),
        (
            "client-ack",
            ClientMsg::Ack {
                id: ENVELOPE_ID.into(),
            },
        ),
        (
            "client-register_push",
            ClientMsg::RegisterPush {
                token: push_token(),
            },
        ),
        (
            "client-unregister_push",
            ClientMsg::UnregisterPush {
                token: push_token(),
            },
        ),
    ]
}

fn server_frames() -> Vec<(&'static str, ServerMsg)> {
    vec![
        (
            "server-compatible",
            ServerMsg::Compatible {
                protocol_version: 5,
                relay_version: RELAY_VERSION.into(),
                min_protocol_version: 5,
                max_protocol_version: 5,
            },
        ),
        (
            "server-incompatible",
            ServerMsg::Incompatible {
                relay_version: RELAY_VERSION.into(),
                min_protocol_version: 6,
                max_protocol_version: 7,
            },
        ),
        ("server-challenge", ServerMsg::Challenge { nonce: nonce() }),
        (
            "server-envelope",
            ServerMsg::Envelope {
                id: ENVELOPE_ID.into(),
                ciphertext: CIPHERTEXT.into(),
                ts: TIMESTAMP,
            },
        ),
        (
            "server-published",
            ServerMsg::Published {
                id: ENVELOPE_ID.into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
        (
            "server-ok",
            ServerMsg::Ok {
                detail: "subscribed".into(),
            },
        ),
        (
            "server-error",
            ServerMsg::Error {
                message: "rate limited".into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
    ]
}

#[test]
fn the_corpus_holds_every_mailbox_frame_the_tests_name() {
    let names = client_frames()
        .into_iter()
        .map(|(name, _)| name)
        .chain(server_frames().into_iter().map(|(name, _)| name))
        .map(String::from);
    assert_covers(&frames(PROTOCOL), names);
}

#[test]
fn client_frames_in_the_corpus_parse_to_their_messages() {
    let corpus = frames(PROTOCOL);
    for (name, expected) in client_frames() {
        let parsed: ClientMsg = serde_json::from_value(corpus[name].clone())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(parsed, expected, "{name}");
    }
}

#[test]
fn server_frames_serialize_to_the_corpus() {
    let corpus = frames(PROTOCOL);
    for (name, message) in server_frames() {
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            corpus[name],
            "{name}"
        );
    }
}
