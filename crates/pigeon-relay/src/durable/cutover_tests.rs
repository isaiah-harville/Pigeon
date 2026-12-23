// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;

use rusqlite::{Connection, params};
use tempfile::tempdir;

use super::{CutoverReport, run};
use crate::durable::coordinator::COORDINATOR_SCHEMA;
use crate::durable::group_schema::post_quantum_schema;
use crate::durable::mailbox::MAILBOX_SCHEMA;
use crate::durable::{
    COORDINATOR_DATABASE, CoordinatorJournal, DurableError, GROUP_DATABASE, GroupJournal,
    MailboxJournal,
};
use crate::invite::{INVITE_DATABASE, SCHEMA as INVITE_SCHEMA};
use crate::signing::{PUBLIC_KEY_BYTES, SigningKey};

fn create(dir: &Path, name: &str, schema: &str, version: i64) -> Connection {
    let connection = Connection::open(dir.join(name)).unwrap();
    connection.execute_batch(schema).unwrap();
    connection
        .pragma_update(None, "user_version", version)
        .unwrap();
    connection
}

fn insert_group(connection: &Connection, id: u8, controller: &[u8], capability: &[u8]) {
    connection
        .execute(
            "INSERT INTO groups (coordination_id, permanent_controller_public_key,
                 authorization_generation, next_sequence, revoked_at, registered_at,
                 coordinator_active, last_activity_at)
             VALUES (?1, ?2, 0, 2, NULL, 1, 1, 1)",
            params![[id; 32].as_slice(), controller],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO capabilities VALUES (?1, ?2, ?3, 1, 1, 1, 0)",
            params![[id; 32].as_slice(), [id; 32].as_slice(), capability],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO entries VALUES (?1, 1, x'00', 1)",
            params![[id; 32].as_slice()],
        )
        .unwrap();
}

/// A state directory exactly as a pre-ML-DSA relay leaves it: Ed25519 keys,
/// 64-byte receipt signatures, and envelopes addressed to Ed25519 keys.
fn classical_state(dir: &Path) {
    let groups = create(dir, GROUP_DATABASE, &post_quantum_schema(), 5);
    insert_group(&groups, 1, &[1; 32], &[1; 32]);
    insert_group(&groups, 2, &[2; 32], &[2; 32]);
    groups
        .execute(
            "INSERT INTO retired_groups VALUES (?1, ?2, 1)",
            params![[3_u8; 32].as_slice(), [3_u8; 32].as_slice()],
        )
        .unwrap();

    let coordinator = create(dir, COORDINATOR_DATABASE, COORDINATOR_SCHEMA, 1);
    coordinator
        .execute(
            "INSERT INTO metadata VALUES ('coordinator_public_key', ?1)",
            params![[4_u8; 32].as_slice()],
        )
        .unwrap();
    coordinator
        .execute(
            "INSERT INTO logs VALUES (?1, 2, ?2)",
            params![[1_u8; 32].as_slice(), [5_u8; 32].as_slice()],
        )
        .unwrap();
    coordinator
        .execute(
            "INSERT INTO candidates VALUES (?1, 1, ?2, 0, ?2, ?3, x'00', 1, ?1)",
            params![
                [1_u8; 32].as_slice(),
                [0_u8; 32].as_slice(),
                [6_u8; 64].as_slice()
            ],
        )
        .unwrap();

    let mailboxes = create(dir, "mailboxes.sqlite3", MAILBOX_SCHEMA, 1);
    mailboxes
        .execute(
            "INSERT INTO envelopes (mailbox, id, ciphertext, timestamp) VALUES (?1, 'a', 'b', 1)",
            params![hex::encode([7_u8; 32])],
        )
        .unwrap();

    let invites = create(dir, INVITE_DATABASE, INVITE_SCHEMA, 1);
    invites
        .execute(
            "INSERT INTO envelopes VALUES (x'01', ?1, 'c', 1, 4102444800)",
            params![[8_u8; 32].as_slice()],
        )
        .unwrap();
}

#[test]
fn cutover_removes_every_classical_row_and_reports_counts() {
    let directory = tempdir().unwrap();
    classical_state(directory.path());

    let report = run(directory.path()).unwrap();

    assert_eq!(
        report,
        Some(CutoverReport {
            group_registrations: 2,
            retired_groups: 1,
            coordinator_candidates: 1,
            mailbox_envelopes: 1,
            invite_envelopes: 1,
        })
    );
    let groups = Connection::open(directory.path().join(GROUP_DATABASE)).unwrap();
    for table in ["groups", "capabilities", "entries", "retired_groups"] {
        let count: i64 = groups
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "{table} kept classical rows");
    }
}

#[test]
fn cut_over_state_opens_under_a_new_coordinator_key_and_is_not_purged_again() {
    let directory = tempdir().unwrap();
    classical_state(directory.path());
    run(directory.path()).unwrap();
    let key = SigningKey::from_seed(&[9; 32]).public_key();

    assert!(
        GroupJournal::open(directory.path())
            .unwrap()
            .active_groups(0)
            .unwrap()
            .is_empty()
    );
    assert!(
        CoordinatorJournal::open(directory.path(), &key)
            .unwrap()
            .load(0)
            .unwrap()
            .is_empty()
    );
    assert!(
        MailboxJournal::open(directory.path())
            .unwrap()
            .load(0)
            .unwrap()
            .is_empty()
    );

    let groups = Connection::open(directory.path().join(GROUP_DATABASE)).unwrap();
    insert_group(&groups, 9, &[9; PUBLIC_KEY_BYTES], &[9; PUBLIC_KEY_BYTES]);
    drop(groups);
    assert_eq!(run(directory.path()).unwrap(), None);
    assert_eq!(
        GroupJournal::open(directory.path())
            .unwrap()
            .active_groups(0)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn fresh_state_directory_needs_no_cutover() {
    let directory = tempdir().unwrap();
    assert_eq!(run(directory.path()).unwrap(), None);
}

#[test]
fn journals_refuse_a_database_that_skipped_the_cutover() {
    let directory = tempdir().unwrap();
    classical_state(directory.path());
    assert!(matches!(
        GroupJournal::open(directory.path()),
        Err(DurableError::UnsupportedSchema(5))
    ));
    let key = SigningKey::from_seed(&[9; 32]).public_key();
    assert!(matches!(
        CoordinatorJournal::open(directory.path(), &key),
        Err(DurableError::UnsupportedSchema(1))
    ));
}

#[test]
fn report_line_carries_counts_and_no_key_material() {
    let line = CutoverReport {
        group_registrations: 2,
        retired_groups: 1,
        coordinator_candidates: 3,
        mailbox_envelopes: 4,
        invite_envelopes: 5,
    }
    .to_string();
    assert!(!line.contains('\n'));
    assert!(line.contains("2 group registrations"));
    assert!(line.contains("5 invite envelopes"));
}
