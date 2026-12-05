// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use crate::corpus::{assert_covers, frames, hex_of, RELAY_VERSION};
use crate::signing::SIGNATURE_BYTES;

use super::protocol::{error, BlobClientMsg, BlobServerMsg, PutHeader, PutTarget, Reason};

const PROTOCOL: &str = "blob-v1";
const LOCATOR: [u8; 32] = [0x3c; 32];
const SIZE: u64 = crate::limits::MAX_BLOB_BYTES as u64;

/// A client frame as the connection reads it, comparable field by field.
#[derive(Debug, PartialEq)]
enum Read {
    Hello(u32, u32),
    Mailbox {
        locator: [u8; 32],
        recipient: [u8; 32],
        size: u64,
    },
    Group {
        locator: [u8; 32],
        coordination_id: [u8; 32],
        capability_id: [u8; 32],
        readers: u32,
        signature: Vec<u8>,
        size: u64,
    },
    Get(String),
}

fn header(put: Result<PutHeader, Option<[u8; 32]>>) -> Read {
    let header = put.expect("the corpus put parses");
    match header.target {
        PutTarget::Mailbox(recipient) => Read::Mailbox {
            locator: header.locator,
            recipient,
            size: header.size,
        },
        PutTarget::Group(group) => Read::Group {
            locator: header.locator,
            coordination_id: group.coordination_id,
            capability_id: group.capability_id,
            readers: group.readers,
            signature: group.signature.as_bytes().to_vec(),
            size: header.size,
        },
    }
}

fn read(message: BlobClientMsg) -> Read {
    match message {
        BlobClientMsg::Hello {
            min_protocol_version,
            max_protocol_version,
        } => Read::Hello(min_protocol_version, max_protocol_version),
        BlobClientMsg::PutMailbox(put) => header(put.parse()),
        BlobClientMsg::PutGroup(put) => header(put.parse()),
        BlobClientMsg::Get { locator } => Read::Get(locator),
    }
}

fn client_frames() -> Vec<(&'static str, Read)> {
    vec![
        ("client-hello", Read::Hello(1, 1)),
        (
            "client-put_mailbox",
            Read::Mailbox {
                locator: LOCATOR,
                recipient: [0xcd; 32],
                size: SIZE,
            },
        ),
        (
            "client-put_group",
            Read::Group {
                locator: LOCATOR,
                coordination_id: std::array::from_fn(|index| index as u8),
                capability_id: [0x06; 32],
                readers: 3,
                signature: vec![0x08; SIGNATURE_BYTES],
                size: SIZE,
            },
        ),
        ("client-get", Read::Get(hex_of(0x3c, 32))),
    ]
}

fn server_frames() -> Vec<(&'static str, BlobServerMsg)> {
    vec![
        (
            "server-compatible",
            BlobServerMsg::Compatible {
                protocol_version: 1,
                relay_version: RELAY_VERSION.into(),
                min_protocol_version: 1,
                max_protocol_version: 1,
            },
        ),
        (
            "server-incompatible",
            BlobServerMsg::Incompatible {
                relay_version: RELAY_VERSION.into(),
                min_protocol_version: 2,
                max_protocol_version: 3,
            },
        ),
        (
            "server-stored",
            BlobServerMsg::Stored {
                locator: hex_of(0x3c, 32),
            },
        ),
        (
            "server-blob",
            BlobServerMsg::Blob {
                locator: hex_of(0x3c, 32),
                size: SIZE,
            },
        ),
        (
            "server-missing",
            BlobServerMsg::Missing {
                locator: hex_of(0x3c, 32),
            },
        ),
        ("server-error", error(Some(&LOCATOR), Reason::AtCapacity)),
    ]
}

#[test]
fn the_corpus_holds_every_blob_frame_the_tests_name() {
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
        let parsed: BlobClientMsg = serde_json::from_value(corpus[name].clone())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(read(parsed), expected, "{name}");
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
