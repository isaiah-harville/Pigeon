// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The golden relay frames in `proto/relay/`. The relay, the Rust client, and
//! the app all test against these files; their README lists the fixed values.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::signing::{PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

pub const REQUEST_ID: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
pub const ENVELOPE_ID: &str = "0123456789abcdef0123456789abcdef";
pub const CIPHERTEXT: &str = "AQID";
pub const RELAY_VERSION: &str = "1.2.3";
pub const TIMESTAMP: u64 = 1_700_000_000;

/// Every frame of one protocol, keyed by file stem (`client-hello`).
pub fn frames(protocol: &str) -> BTreeMap<String, Value> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../proto/relay")
        .join(protocol);
    std::fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let bytes = std::fs::read(&path).unwrap();
            let frame = serde_json::from_slice(&bytes)
                .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));
            (name, frame)
        })
        .collect()
}

/// Fails unless the test's table names exactly the corpus files.
pub fn assert_covers(corpus: &BTreeMap<String, Value>, names: impl IntoIterator<Item = String>) {
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort();
    assert_eq!(corpus.keys().cloned().collect::<Vec<_>>(), names);
}

/// Checks one protocol directory against its tables: they name exactly its
/// files, each client file parses to its message, and each server message
/// serializes to its file.
pub fn assert_corpus<C, S>(protocol: &str, client: Vec<(&str, C)>, server: Vec<(&str, S)>)
where
    C: DeserializeOwned + PartialEq + Debug,
    S: Serialize,
{
    let corpus = frames(protocol);
    let names = client
        .iter()
        .map(|(name, _)| *name)
        .chain(server.iter().map(|(name, _)| *name))
        .map(String::from);
    assert_covers(&corpus, names);
    for (name, expected) in client {
        let parsed: C = serde_json::from_value(corpus[name].clone())
            .unwrap_or_else(|error| panic!("{protocol}/{name}: {error}"));
        assert_eq!(parsed, expected, "{protocol}/{name}");
    }
    for (name, message) in server {
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            corpus[name],
            "{protocol}/{name}"
        );
    }
}

pub fn hex_of(byte: u8, count: usize) -> String {
    hex::encode(vec![byte; count])
}

pub fn base64_of(byte: u8, count: usize) -> String {
    B64.encode(vec![byte; count])
}

pub fn public_key() -> String {
    hex_of(0x07, PUBLIC_KEY_BYTES)
}

pub fn signature() -> String {
    base64_of(0x08, SIGNATURE_BYTES)
}

pub fn nonce() -> String {
    base64_of(0x09, 32)
}

pub fn push_token() -> String {
    hex_of(0xa1, 32)
}
