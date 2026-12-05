// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The one-time post-quantum cutover of a pre-ML-DSA relay's databases.
//!
//! Every row an older relay wrote is bound to Ed25519: group registrations and
//! retirement records hold Ed25519 capability keys, coordinator logs were signed
//! by the Ed25519 coordinator key, and mailbox and invite envelopes are
//! addressed to Ed25519 public keys. None of it can be used after the cutover:
//! a 32-byte key never verifies, no client can authenticate to an Ed25519
//! address, and receipts under the old key never verify against the new one.
//! So the cutover deletes those rows instead of refusing to start, which would
//! leave the operator a crash loop with no safe fix. Rows already written by
//! this relay are never touched: each database is purged only while it is at
//! its last pre-cutover schema version, inside one transaction that also moves
//! it to the current version, so rerunning after a crash finishes the work.

use std::fmt;
use std::path::Path;

use rusqlite::{params, Connection, Transaction};

use super::coordinator::{COORDINATOR_DATABASE, COORDINATOR_SCHEMA_VERSION};
use super::group::{upgrade_legacy_group_schema, GROUP_DATABASE};
use super::group_schema::POST_QUANTUM_GROUP_SCHEMA_VERSION;
use super::mailbox::{MAILBOX_DATABASE, MAILBOX_SCHEMA_VERSION};
use super::{open, DurableError};
use crate::invite::{INVITE_DATABASE, INVITE_SCHEMA_VERSION};
use crate::signing::PUBLIC_KEY_BYTES;

const KEY_BYTES: i64 = PUBLIC_KEY_BYTES as i64;

/// Rows each database lost. Counts only: never keys, addresses, or content.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CutoverReport {
    pub group_registrations: usize,
    pub retired_groups: usize,
    pub coordinator_candidates: usize,
    pub mailbox_envelopes: usize,
    pub invite_envelopes: usize,
}

impl fmt::Display for CutoverReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "pigeon-relay: post-quantum cutover removed Ed25519-bound state: \
             {} group registrations, {} retired group records, {} coordinator candidates, \
             {} mailbox envelopes, {} invite envelopes",
            self.group_registrations,
            self.retired_groups,
            self.coordinator_candidates,
            self.mailbox_envelopes,
            self.invite_envelopes
        )
    }
}

/// Purges every pre-cutover database in `dir`. Returns `None` when no database
/// needed it: a fresh state directory or one already cut over.
pub fn run(dir: &Path) -> Result<Option<CutoverReport>, DurableError> {
    let mut report = CutoverReport::default();
    let mut ran = false;

    if let Some(mut connection) = existing(dir, GROUP_DATABASE)? {
        upgrade_legacy_group_schema(&mut connection)?;
        ran |= purge(
            &mut connection,
            POST_QUANTUM_GROUP_SCHEMA_VERSION,
            |transaction| {
                report.group_registrations = transaction.execute(
                    "DELETE FROM groups WHERE length(permanent_controller_public_key) != ?1
                    OR coordination_id IN (SELECT coordination_id FROM capabilities
                                           WHERE length(public_key) != ?1)",
                    params![KEY_BYTES],
                )?;
                report.retired_groups = transaction.execute(
                "DELETE FROM retired_groups WHERE length(permanent_controller_public_key) != ?1",
                params![KEY_BYTES],
            )?;
                Ok(())
            },
        )?;
    }
    if let Some(mut connection) = existing(dir, COORDINATOR_DATABASE)? {
        ran |= purge(&mut connection, COORDINATOR_SCHEMA_VERSION, |transaction| {
            report.coordinator_candidates = transaction.execute("DELETE FROM candidates", [])?;
            transaction.execute("DELETE FROM logs", [])?;
            transaction.execute("DELETE FROM metadata", [])?;
            Ok(())
        })?;
    }
    if let Some(mut connection) = existing(dir, MAILBOX_DATABASE)? {
        ran |= purge(&mut connection, MAILBOX_SCHEMA_VERSION, |transaction| {
            report.mailbox_envelopes = transaction.execute("DELETE FROM envelopes", [])?;
            Ok(())
        })?;
    }
    if let Some(mut connection) = existing(dir, INVITE_DATABASE)? {
        ran |= purge(&mut connection, INVITE_SCHEMA_VERSION, |transaction| {
            report.invite_envelopes = transaction.execute("DELETE FROM envelopes", [])?;
            Ok(())
        })?;
    }
    Ok(ran.then_some(report))
}

fn existing(dir: &Path, name: &str) -> Result<Option<Connection>, DurableError> {
    let path = dir.join(name);
    if !path.exists() {
        return Ok(None);
    }
    open(&path).map(Some)
}

/// Runs `delete` and moves the database to `version` in one transaction, only
/// when the database sits at the version just before it.
fn purge(
    connection: &mut Connection,
    version: i64,
    delete: impl FnOnce(&Transaction<'_>) -> Result<(), DurableError>,
) -> Result<bool, DurableError> {
    let current: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current != version - 1 {
        return Ok(false);
    }
    let transaction = connection.transaction()?;
    delete(&transaction)?;
    transaction.pragma_update(None, "user_version", version)?;
    transaction.commit()?;
    Ok(true)
}

#[cfg(test)]
#[path = "cutover_tests.rs"]
mod tests;
