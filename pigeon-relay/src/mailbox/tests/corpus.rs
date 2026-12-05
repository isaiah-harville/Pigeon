// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use crate::corpus::{
    assert_corpus, hex_of, nonce, public_key, push_token, signature, CIPHERTEXT, ENVELOPE_ID,
    RELAY_VERSION, REQUEST_ID, TIMESTAMP,
};

use super::{ClientMsg, ServerMsg};
use crate::mailbox::protocol::Delivery;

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
                delivery: None,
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

fn v6_client_frames() -> Vec<(&'static str, ClientMsg)> {
    let publish = |delivery| ClientMsg::Publish {
        recipient: hex_of(0xcd, 32),
        ciphertext: CIPHERTEXT.into(),
        request_id: Some(REQUEST_ID.into()),
        delivery: Some(delivery),
    };
    vec![
        (
            "client-hello",
            ClientMsg::Hello {
                min_protocol_version: 5,
                max_protocol_version: 6,
            },
        ),
        ("client-publish-quiet", publish(Delivery::Quiet)),
        ("client-publish-live", publish(Delivery::Live)),
    ]
}

fn v6_server_frames() -> Vec<(&'static str, ServerMsg)> {
    vec![
        (
            "server-compatible",
            ServerMsg::Compatible {
                protocol_version: 6,
                relay_version: RELAY_VERSION.into(),
                min_protocol_version: 5,
                max_protocol_version: 6,
            },
        ),
        (
            "server-signal",
            ServerMsg::Signal {
                ciphertext: CIPHERTEXT.into(),
            },
        ),
    ]
}

#[test]
fn the_mailbox_v5_corpus_matches_the_relay_frames() {
    assert_corpus("mailbox-v5", client_frames(), server_frames());
}

#[test]
fn the_mailbox_v6_corpus_matches_the_frames_protocol_6_adds() {
    assert_corpus("mailbox-v6", v6_client_frames(), v6_server_frames());
}
