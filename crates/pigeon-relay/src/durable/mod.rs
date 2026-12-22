// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Durable state for group mailboxes and the MLS commit coordinator.
//!
//! The in-memory stores remain the query path. Every successful mutation is
//! written through to SQLite while the owning store's lock is still held, so no
//! client can observe state that is not on disk. A failed write stops the
//! process instead of continuing: otherwise a restart could forget an append the
//! relay already acknowledged or, worse, re-sign a different candidate at a
//! coordinator sequence that clients already hold.
//!
//! The database holds exactly what the relay already holds in memory: opaque
//! ciphertext and MLS candidates, public capability keys, cursors, generations,
//! and timestamps. Expiry and cursor garbage collection are applied lazily on
//! disk, so the database may briefly hold rows memory has dropped; loading
//! re-applies both rules. Pairwise mailboxes are journaled too: a `published`
//! receipt lets the sender retire its copy, so the relay copy is often the only
//! one while the recipient is offline or its phone is locked.
//!
//! SQLite stores signed 64-bit integers. Several persisted values are chosen by
//! clients (for example authorization generations), so `u64` values are stored
//! as bit-preserving `i64` casts rather than range-checked conversions: a large
//! client value must round-trip, never fail a write and stop the relay.

use std::fmt;
use std::path::Path;

use rusqlite::Connection;

use crate::signing::PublicKey;

mod coordinator;
mod cutover;
mod group;
mod group_authorization;
mod group_schema;
mod mailbox;
mod push;

#[cfg(test)]
pub use coordinator::COORDINATOR_DATABASE;
pub use coordinator::{CandidateWrite, CoordinatorJournal, LogRecord};
pub use cutover::run as post_quantum_cutover;
#[cfg(test)]
pub use group::GROUP_DATABASE;
pub use group::{reclaim_empty_group, CapabilityRecord, GroupJournal, GroupRecord};
pub use group_authorization::{GroupAuthorization, ReplacedAt};
pub use mailbox::{MailboxEnvelopeRecord, MailboxJournal};
#[cfg(test)]
pub use push::PUSH_DATABASE;
pub use push::{PushJournal, PushRecord};

#[derive(Debug)]
pub enum DurableError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    UnsupportedSchema(i64),
    CoordinatorKeyMismatch,
    Corrupt(&'static str),
}

impl fmt::Display for DurableError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(formatter, "sqlite: {error}"),
            Self::Io(error) => write!(formatter, "io: {error}"),
            Self::UnsupportedSchema(version) => {
                write!(formatter, "unsupported durable schema version {version}")
            }
            Self::CoordinatorKeyMismatch => write!(
                formatter,
                "coordinator signing seed does not match the key that signed the stored \
                 receipt logs; restore the original PIGEON_COORDINATOR_MLDSA65_SEED_HEX"
            ),
            Self::Corrupt(what) => write!(formatter, "corrupt durable state: {what}"),
        }
    }
}

impl std::error::Error for DurableError {}

impl From<rusqlite::Error> for DurableError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<std::io::Error> for DurableError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// Stops the relay after a failed durable write. Called while the store lock is
/// held, so the unpersisted in-memory change is never served to any client.
pub fn fail_stop(error: DurableError) -> ! {
    // Durable errors carry no addresses, keys, or content.
    eprintln!(
        "pigeon-relay: durable state write failed ({error}); stopping so no unpersisted \
         state is served"
    );
    std::process::abort()
}

pub fn prepare_data_dir(dir: &Path) -> Result<(), DurableError> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub(crate) fn open(path: &Path) -> Result<Connection, DurableError> {
    let connection = Connection::open(path)?;
    // WAL with FULL synchronization: a commit is on stable storage before the
    // relay replies, so an acknowledged append or signed receipt survives power
    // loss as well as a process restart.
    connection.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    connection.pragma_update(None, "synchronous", "FULL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(connection)
}

pub(crate) fn migrate(
    connection: &mut Connection,
    schema: &str,
    version: i64,
) -> Result<(), DurableError> {
    let current: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if current == version {
        return Ok(());
    }
    if current != 0 {
        return Err(DurableError::UnsupportedSchema(current));
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(schema)?;
    transaction.pragma_update(None, "user_version", version)?;
    transaction.commit()?;
    Ok(())
}

pub(super) fn to_sql(value: u64) -> i64 {
    value as i64
}

pub(super) fn from_sql(value: i64) -> u64 {
    value as u64
}

pub(super) fn public_key(bytes: Vec<u8>, what: &'static str) -> Result<PublicKey, DurableError> {
    PublicKey::from_bytes(&bytes).ok_or(DurableError::Corrupt(what))
}

pub(super) fn fixed<const N: usize>(
    bytes: Vec<u8>,
    what: &'static str,
) -> Result<[u8; N], DurableError> {
    bytes.try_into().map_err(|_| DurableError::Corrupt(what))
}
