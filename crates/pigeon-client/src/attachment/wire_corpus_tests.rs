// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client side of the golden blob frames in `proto/relay/blob-v1/`, which
//! the relay tests against too.

use std::collections::BTreeSet;
use std::path::PathBuf;

use pigeon_core::{BlobPutAuthorization, Signature, SIGNATURE_BYTES};
use serde_json::Value;

use super::wire::{parse, ClientFrame, Refusal, ServerFrame};

const LOCATOR: [u8; 32] = [0x3c; 32];
const BLOB_SIZE: usize = pigeon_core::MAX_BLOB_BYTES;

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../proto/relay/blob-v1")
}

fn corpus(name: &str) -> String {
    let path = corpus_dir().join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn coordination_id() -> [u8; 32] {
    std::array::from_fn(|index| index as u8)
}

fn client_frames() -> Vec<(&'static str, ClientFrame)> {
    let authorization = BlobPutAuthorization {
        coordination_id: coordination_id(),
        capability_id: [0x06; 32],
        signature: Signature::from_bytes(&[0x08; SIGNATURE_BYTES]).unwrap(),
    };
    vec![
        ("client-hello", ClientFrame::hello()),
        (
            "client-put_mailbox",
            ClientFrame::put_mailbox(&LOCATOR, &[0xcd; 32], BLOB_SIZE),
        ),
        (
            "client-put_group",
            ClientFrame::put_group(&LOCATOR, &authorization, 3, BLOB_SIZE),
        ),
        ("client-get", ClientFrame::get(&LOCATOR)),
    ]
}

fn server_frames() -> Vec<(&'static str, ServerFrame)> {
    vec![
        (
            "server-compatible",
            ServerFrame::Compatible {
                protocol_version: 1,
            },
        ),
        (
            "server-incompatible",
            ServerFrame::Incompatible {
                min_protocol_version: 2,
                max_protocol_version: 3,
            },
        ),
        ("server-stored", ServerFrame::Stored { locator: LOCATOR }),
        (
            "server-blob",
            ServerFrame::Blob {
                locator: LOCATOR,
                size: BLOB_SIZE as u64,
            },
        ),
        ("server-missing", ServerFrame::Missing { locator: LOCATOR }),
        (
            "server-error",
            ServerFrame::Error {
                locator: Some(LOCATOR),
                reason: Refusal::AtCapacity,
            },
        ),
    ]
}

#[test]
fn the_corpus_holds_every_blob_frame_the_tests_name() {
    let on_disk: BTreeSet<String> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            path.file_stem().unwrap().to_str().unwrap().to_owned()
        })
        .collect();
    let named: BTreeSet<String> = client_frames()
        .iter()
        .map(|(name, _)| *name)
        .chain(server_frames().iter().map(|(name, _)| *name))
        .map(String::from)
        .collect();
    assert_eq!(on_disk, named);
}

#[test]
fn client_blob_frames_serialize_to_the_corpus() {
    for (name, frame) in client_frames() {
        let sent: Value = serde_json::from_str(&frame.to_json()).unwrap();
        let expected: Value = serde_json::from_str(&corpus(name)).unwrap();
        assert_eq!(sent, expected, "{name}");
    }
}

#[test]
fn server_blob_frames_in_the_corpus_parse_to_their_values() {
    for (name, expected) in server_frames() {
        assert_eq!(parse(&corpus(name)), Ok(expected), "{name}");
    }
}
