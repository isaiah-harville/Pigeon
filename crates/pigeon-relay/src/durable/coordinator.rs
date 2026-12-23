// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use super::{DurableError, fixed, from_sql, migrate, open, to_sql};
use crate::signing::{PublicKey, Signature};

pub const COORDINATOR_DATABASE: &str = "coordinator.sqlite3";
/// Version 2 is the post-quantum cutover (see `cutover`): receipts are
/// signed with ML-DSA-65.
pub(super) const COORDINATOR_SCHEMA_VERSION: i64 = 2;
const COORDINATOR_KEY: &str = "coordinator_public_key";

pub(super) const COORDINATOR_SCHEMA: &str = "
    CREATE TABLE metadata (
        key TEXT PRIMARY KEY NOT NULL,
        value BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE logs (
        coordination_id BLOB PRIMARY KEY NOT NULL,
        next_sequence INTEGER NOT NULL,
        receipt_head BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE candidates (
        coordination_id BLOB NOT NULL
            REFERENCES logs(coordination_id) ON DELETE CASCADE,
        sequence INTEGER NOT NULL,
        prior_receipt_hash BLOB NOT NULL,
        claimed_base_epoch INTEGER NOT NULL,
        entry_hash BLOB NOT NULL,
        signature BLOB NOT NULL,
        candidate BLOB NOT NULL,
        timestamp INTEGER NOT NULL,
        submitter_capability_id BLOB NOT NULL,
        PRIMARY KEY (coordination_id, sequence)
    );
    CREATE INDEX candidates_by_timestamp ON candidates(timestamp);
";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateRecord {
    pub sequence: u64,
    pub prior_receipt_hash: [u8; 32],
    pub claimed_base_epoch: u64,
    pub entry_hash: [u8; 32],
    pub signature: Signature,
    pub candidate: Vec<u8>,
    pub timestamp: u64,
    pub submitter_capability_id: [u8; 32],
}

pub struct CandidateWrite<'a> {
    pub sequence: u64,
    pub prior_receipt_hash: [u8; 32],
    pub claimed_base_epoch: u64,
    pub entry_hash: [u8; 32],
    pub signature: Signature,
    pub candidate: &'a [u8],
    pub timestamp: u64,
    pub submitter_capability_id: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LogRecord {
    pub coordination_id: [u8; 32],
    pub next_sequence: u64,
    pub receipt_head: [u8; 32],
    pub candidates: Vec<CandidateRecord>,
}

pub struct CoordinatorJournal {
    connection: Connection,
}

impl CoordinatorJournal {
    /// Opens the coordinator database and binds it to `public_key`. Stored
    /// receipt chains were signed by one key; continuing them with another
    /// would break every group's chain, so a mismatch refuses to start.
    pub fn open(dir: &Path, public_key: &PublicKey) -> Result<Self, DurableError> {
        let mut connection = open(&dir.join(COORDINATOR_DATABASE))?;
        migrate(
            &mut connection,
            COORDINATOR_SCHEMA,
            COORDINATOR_SCHEMA_VERSION,
        )?;
        let stored: Option<Vec<u8>> = connection
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                params![COORDINATOR_KEY],
                |row| row.get(0),
            )
            .optional()?;
        match stored {
            Some(stored) if stored != public_key.as_bytes() => {
                return Err(DurableError::CoordinatorKeyMismatch);
            }
            Some(_) => {}
            None => {
                connection.execute(
                    "INSERT INTO metadata (key, value) VALUES (?1, ?2)",
                    params![COORDINATOR_KEY, public_key.as_bytes().as_slice()],
                )?;
            }
        }
        Ok(Self { connection })
    }

    pub fn load(&self, cutoff: u64) -> Result<Vec<LogRecord>, DurableError> {
        let mut logs = Vec::new();
        let mut statement = self.connection.prepare(
            "SELECT coordination_id, next_sequence, receipt_head
             FROM logs ORDER BY coordination_id",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            logs.push(LogRecord {
                coordination_id: fixed(row.get(0)?, "coordination id")?,
                next_sequence: from_sql(row.get(1)?),
                receipt_head: fixed(row.get(2)?, "receipt head")?,
                candidates: Vec::new(),
            });
        }
        for log in &mut logs {
            let mut candidates = self.connection.prepare_cached(
                "SELECT sequence, prior_receipt_hash, claimed_base_epoch, entry_hash,
                        signature, candidate, timestamp, submitter_capability_id
                 FROM candidates
                 WHERE coordination_id = ?1 AND timestamp >= ?2
                 ORDER BY sequence",
            )?;
            let mut rows =
                candidates.query(params![log.coordination_id.as_slice(), to_sql(cutoff)])?;
            while let Some(row) = rows.next()? {
                log.candidates.push(CandidateRecord {
                    sequence: from_sql(row.get(0)?),
                    prior_receipt_hash: fixed(row.get(1)?, "prior receipt hash")?,
                    claimed_base_epoch: from_sql(row.get(2)?),
                    entry_hash: fixed(row.get(3)?, "entry hash")?,
                    signature: Signature::from_bytes(&row.get::<_, Vec<u8>>(4)?)
                        .ok_or(DurableError::Corrupt("receipt signature"))?,
                    candidate: row.get(5)?,
                    timestamp: from_sql(row.get(6)?),
                    submitter_capability_id: fixed(row.get(7)?, "submitter capability")?,
                });
            }
        }
        Ok(logs)
    }

    pub fn record_candidate(
        &mut self,
        coordination_id: &[u8; 32],
        next_sequence: u64,
        receipt_head: &[u8; 32],
        candidate: &CandidateWrite<'_>,
    ) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO logs (coordination_id, next_sequence, receipt_head)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (coordination_id) DO UPDATE SET
                 next_sequence = excluded.next_sequence,
                 receipt_head = excluded.receipt_head",
            params![
                coordination_id.as_slice(),
                to_sql(next_sequence),
                receipt_head.as_slice()
            ],
        )?;
        transaction.execute(
            "INSERT INTO candidates (coordination_id, sequence, prior_receipt_hash,
                                     claimed_base_epoch, entry_hash, signature, candidate,
                                     timestamp, submitter_capability_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                coordination_id.as_slice(),
                to_sql(candidate.sequence),
                candidate.prior_receipt_hash.as_slice(),
                to_sql(candidate.claimed_base_epoch),
                candidate.entry_hash.as_slice(),
                candidate.signature.as_bytes().as_slice(),
                candidate.candidate,
                to_sql(candidate.timestamp),
                candidate.submitter_capability_id.as_slice(),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Drops expired candidates. Log heads are kept forever so a chain never
    /// restarts at sequence 1 after its candidates expire.
    pub fn expire(&mut self, cutoff: u64) -> Result<(), DurableError> {
        self.connection.execute(
            "DELETE FROM candidates WHERE timestamp < ?1",
            params![to_sql(cutoff)],
        )?;
        Ok(())
    }
}
