// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::{Config, DepositError, Store};
use crate::durable::post_quantum_cutover;

const GROUP: [u8; 32] = [1; 32];
const OTHER_GROUP: [u8; 32] = [2; 32];

fn config() -> Config {
    Config {
        ttl_secs: 60,
        max_welcome_bytes: 16,
        max_per_group: 2,
        max_group_bytes: 24,
        max_total_bytes: 40,
    }
}

fn open(directory: &tempfile::TempDir, now: u64) -> Store {
    Store::open(directory.path(), config(), now).unwrap()
}

fn fetch_count(store: &mut Store, locator: [u8; 32], now: u64) -> usize {
    std::iter::from_fn(|| store.fetch(locator, now)).count()
}

#[test]
fn deposited_welcome_is_fetched_by_its_locator() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [7; 32], b"welcome", 2, 1).unwrap();
    assert_eq!(store.fetch([7; 32], 2), Some(b"welcome".to_vec()));
    assert_eq!(store.fetch([8; 32], 2), None);
}

#[test]
fn each_reader_gets_three_fetches_and_the_last_deletes_the_drop() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [7; 32], b"welcome", 2, 1).unwrap();
    assert_eq!(fetch_count(&mut store, [7; 32], 2), 6);
    let rows: i64 = store
        .connection
        .query_row("SELECT COUNT(*) FROM drops", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn identical_redeposit_succeeds_without_charging_quota_or_resetting_the_drop() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [7; 32], b"first", 1, 1).unwrap();
    store.deposit(GROUP, [8; 32], b"second", 1, 1).unwrap();
    store.fetch([7; 32], 2).unwrap();

    assert_eq!(store.deposit(GROUP, [7; 32], b"first", 1, 30), Ok(()));
    assert_eq!(store.deposit(GROUP, [8; 32], b"second", 1, 30), Ok(()));

    let expires_at: i64 = store
        .connection
        .query_row(
            "SELECT expires_at FROM drops WHERE locator = ?1",
            [[8_u8; 32].as_slice()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(expires_at, 61);
    assert_eq!(fetch_count(&mut store, [7; 32], 30), 2);
}

#[test]
fn conflicting_redeposit_is_refused_and_keeps_the_original() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [7; 32], b"first", 1, 1).unwrap();
    assert_eq!(
        store.deposit(GROUP, [7; 32], b"changed", 1, 1),
        Err(DepositError::Rejected)
    );
    assert_eq!(
        store.deposit(OTHER_GROUP, [7; 32], b"first", 1, 1),
        Err(DepositError::Rejected)
    );
    assert_eq!(store.fetch([7; 32], 2), Some(b"first".to_vec()));
}

#[test]
fn empty_oversized_and_out_of_range_reader_deposits_are_refused() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    for (welcome, readers) in [
        (&b""[..], 1),
        (&[0_u8; 17][..], 1),
        (&b"welcome"[..], 0),
        (&b"welcome"[..], 129),
    ] {
        assert_eq!(
            store.deposit(GROUP, [7; 32], welcome, readers, 1),
            Err(DepositError::Rejected)
        );
    }
    assert_eq!(store.deposit(GROUP, [7; 32], b"welcome", 128, 1), Ok(()));
}

#[test]
fn drop_survives_restart_until_it_expires() {
    let directory = tempfile::tempdir().unwrap();
    open(&directory, 1)
        .deposit(GROUP, [7; 32], b"welcome", 1, 1)
        .unwrap();
    assert_eq!(
        open(&directory, 60).fetch([7; 32], 60),
        Some(b"welcome".to_vec())
    );
    let mut expired = open(&directory, 61);
    assert_eq!(expired.fetch([7; 32], 61), None);
    let rows: i64 = expired
        .connection
        .query_row("SELECT COUNT(*) FROM drops", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn expired_drop_is_missing_before_the_sweep_runs() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [7; 32], b"welcome", 1, 1).unwrap();
    assert_eq!(store.fetch([7; 32], 61), None);
}

#[test]
fn group_count_budget_refuses_with_capacity_and_keeps_existing_drops() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [1; 32], b"a", 1, 1).unwrap();
    store.deposit(GROUP, [2; 32], b"b", 1, 1).unwrap();
    assert_eq!(
        store.deposit(GROUP, [3; 32], b"c", 1, 1),
        Err(DepositError::AtCapacity)
    );
    assert_eq!(store.fetch([1; 32], 1), Some(b"a".to_vec()));
    assert_eq!(store.fetch([2; 32], 1), Some(b"b".to_vec()));
    assert_eq!(store.deposit(OTHER_GROUP, [3; 32], b"c", 1, 1), Ok(()));
}

#[test]
fn group_byte_budget_refuses_with_capacity_and_keeps_existing_drops() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [1; 32], &[1; 16], 1, 1).unwrap();
    assert_eq!(
        store.deposit(GROUP, [2; 32], &[2; 9], 1, 1),
        Err(DepositError::AtCapacity)
    );
    assert_eq!(store.deposit(GROUP, [2; 32], &[2; 8], 1, 1), Ok(()));
    assert_eq!(store.fetch([1; 32], 1), Some(vec![1; 16]));
}

#[test]
fn total_byte_budget_refuses_with_capacity_and_keeps_existing_drops() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = open(&directory, 1);
    store.deposit(GROUP, [1; 32], &[1; 16], 1, 1).unwrap();
    store.deposit(OTHER_GROUP, [2; 32], &[2; 16], 1, 1).unwrap();
    assert_eq!(
        store.deposit([3; 32], [3; 32], &[3; 9], 1, 1),
        Err(DepositError::AtCapacity)
    );
    assert_eq!(store.fetch([1; 32], 1), Some(vec![1; 16]));
    assert_eq!(store.fetch([2; 32], 1), Some(vec![2; 16]));
}

#[test]
fn post_quantum_cutover_leaves_welcome_drops_intact() {
    let directory = tempfile::tempdir().unwrap();
    open(&directory, 1)
        .deposit(GROUP, [7; 32], b"welcome", 1, 1)
        .unwrap();
    let invites = crate::invite::Store::open(
        directory.path(),
        crate::invite::Config {
            ttl_secs: 60,
            max_mailboxes: 1,
            max_entries_per_mailbox: 1,
            max_entry_bytes: 1,
            max_total_bytes: 1,
            max_deposits_per_minute: 1,
        },
        1,
    )
    .unwrap();
    drop(invites);
    let connection =
        rusqlite::Connection::open(directory.path().join(crate::invite::INVITE_DATABASE)).unwrap();
    connection
        .pragma_update(
            None,
            "user_version",
            crate::invite::INVITE_SCHEMA_VERSION - 1,
        )
        .unwrap();
    drop(connection);

    assert!(post_quantum_cutover(directory.path()).unwrap().is_some());

    assert_eq!(
        open(&directory, 2).fetch([7; 32], 2),
        Some(b"welcome".to_vec())
    );
}
