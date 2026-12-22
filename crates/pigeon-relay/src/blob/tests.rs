// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::{blob_locator, Blob, Config, PutError, Scope, Store};
use crate::limits::MAX_BLOB_BYTES;

const ALICE: Scope = Scope::Mailbox([1; 32]);
const GROUP: Scope = Scope::Group([1; 32]);
const BOB: Scope = Scope::Mailbox([2; 32]);

fn config() -> Config {
    Config {
        ttl_secs: 60,
        max_scope_bytes: 24,
        max_blobs_per_scope: 3,
        max_total_bytes: 40,
    }
}

fn open(directory: &tempfile::TempDir, now: u64) -> Store {
    Store::open(directory.path(), config(), now).unwrap()
}

fn blob(bytes: &[u8]) -> Blob {
    Blob::verify(blob_locator(bytes), bytes.len() as u64, bytes.to_vec()).unwrap()
}

fn fetch_count(store: &mut Store, blob: &Blob, now: u64) -> usize {
    std::iter::from_fn(|| store.fetch(*blob.locator(), now)).count()
}

fn rows(store: &Store) -> i64 {
    store
        .connection()
        .query_row("SELECT COUNT(*) FROM blobs", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn locator_is_the_domain_separated_sha256_of_the_blob() {
    assert_eq!(
        hex::encode(blob_locator(b"pigeon")),
        "c5f745eed5879331e411a9a3d693739028702b8ba014c20511f22adcc303bec0"
    );
}

#[test]
fn empty_oversized_misdeclared_and_wrongly_named_blobs_are_rejected() {
    let oversized = vec![7_u8; MAX_BLOB_BYTES + 1];
    let full = vec![7_u8; MAX_BLOB_BYTES];
    for (locator, size, bytes) in [
        (blob_locator(b""), 0, Vec::new()),
        (blob_locator(&oversized), oversized.len() as u64, oversized),
        (blob_locator(b"pigeon"), 7, b"pigeon".to_vec()),
        (blob_locator(b"pigeon"), 5, b"pigeon".to_vec()),
        (blob_locator(b"pigeoN"), 6, b"pigeon".to_vec()),
    ] {
        assert_eq!(
            Blob::verify(locator, size, bytes).unwrap_err(),
            PutError::Rejected
        );
    }
    assert!(Blob::verify(blob_locator(&full), full.len() as u64, full).is_ok());
}

#[test]
fn stored_blob_is_fetched_by_its_locator() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    let stored = blob(b"sealed chunk");
    store.put(ALICE, &stored, 1, 1).unwrap();
    assert_eq!(
        store.fetch(*stored.locator(), 2),
        Some(b"sealed chunk".to_vec())
    );
    assert_eq!(store.fetch(blob_locator(b"other"), 2), None);
}

#[test]
fn repeated_put_succeeds_and_charges_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    let first = blob(&[1; 12]);
    store.put(ALICE, &first, 1, 1).unwrap();
    assert_eq!(store.put(ALICE, &first, 1, 2), Ok(()));
    assert_eq!(store.put(ALICE, &first, 1, 3), Ok(()));
    assert_eq!(store.put(ALICE, &blob(&[2; 12]), 1, 3), Ok(()));
    assert_eq!(fetch_count(&mut store, &first, 4), 3);
}

#[test]
fn readers_outside_one_to_128_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    for readers in [0, 129] {
        assert_eq!(
            store.put(GROUP, &blob(b"chunk"), readers, 1),
            Err(PutError::Rejected)
        );
    }
    assert_eq!(store.put(GROUP, &blob(b"chunk"), 128, 1), Ok(()));
}

#[test]
fn each_reader_gets_three_fetches_and_the_last_deletes_the_blob() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    let stored = blob(b"chunk");
    store.put(GROUP, &stored, 2, 1).unwrap();
    assert_eq!(fetch_count(&mut store, &stored, 2), 6);
    assert_eq!(rows(&store), 0);
}

#[test]
fn scope_byte_quota_answers_capacity_and_frees_with_the_last_fetch() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    let first = blob(&[1; 16]);
    store.put(ALICE, &first, 1, 1).unwrap();
    assert_eq!(
        store.put(ALICE, &blob(&[2; 9]), 1, 1),
        Err(PutError::AtCapacity)
    );
    assert_eq!(store.put(BOB, &blob(&[2; 9]), 1, 1), Ok(()));
    assert_eq!(store.put(ALICE, &blob(&[3; 8]), 1, 1), Ok(()));
    assert_eq!(fetch_count(&mut store, &first, 2), 3);
    assert_eq!(store.put(ALICE, &blob(&[2; 9]), 1, 2), Ok(()));
}

#[test]
fn scope_blob_count_quota_answers_capacity() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    for byte in 1..=3 {
        store.put(ALICE, &blob(&[byte]), 1, 1).unwrap();
    }
    assert_eq!(
        store.put(ALICE, &blob(&[4]), 1, 1),
        Err(PutError::AtCapacity)
    );
    assert_eq!(store.put(GROUP, &blob(&[4]), 1, 1), Ok(()));
}

#[test]
fn total_byte_quota_answers_capacity_across_scopes() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.put(ALICE, &blob(&[1; 20]), 1, 1).unwrap();
    store.put(BOB, &blob(&[2; 20]), 1, 1).unwrap();
    assert_eq!(
        store.put(GROUP, &blob(&[3; 1]), 1, 1),
        Err(PutError::AtCapacity)
    );
}

#[test]
fn expired_blob_is_missing_and_its_quota_returns() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    let stored = blob(&[1; 24]);
    store.put(ALICE, &stored, 1, 1).unwrap();
    assert_eq!(store.fetch(*stored.locator(), 61), None);
    store.expire(61).unwrap();
    assert_eq!(rows(&store), 0);
    assert_eq!(store.put(ALICE, &blob(&[2; 24]), 1, 61), Ok(()));
}

#[test]
fn blob_and_its_quota_survive_reopen_until_expiry() {
    let directory = tempfile::tempdir().unwrap();
    let stored = blob(&[1; 16]);
    open(&directory, 1).put(ALICE, &stored, 1, 1).unwrap();

    let mut reopened = open(&directory, 30);
    assert_eq!(
        reopened.put(ALICE, &blob(&[2; 9]), 1, 30),
        Err(PutError::AtCapacity)
    );
    assert_eq!(reopened.fetch(*stored.locator(), 30), Some(vec![1; 16]));
    drop(reopened);

    let mut expired = open(&directory, 61);
    assert_eq!(rows(&expired), 0);
    assert_eq!(expired.put(ALICE, &blob(&[2; 24]), 1, 61), Ok(()));
}
