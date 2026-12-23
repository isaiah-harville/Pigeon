// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Push registrations on disk: the one place the relay stores something that
//! links a mailbox to a device (ADR 0019). Deleted rows are overwritten, and
//! the write-ahead log that may still hold them is emptied before a delete
//! returns.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use super::{DurableError, from_sql, migrate, open, to_sql};

pub const PUSH_DATABASE: &str = "push.sqlite3";
const PUSH_SCHEMA_VERSION: i64 = 1;
/// `WITHOUT ROWID` keeps no insertion order, which would say who registered
/// before whom within a day.
const PUSH_SCHEMA: &str = "
    CREATE TABLE registrations (
        scope TEXT NOT NULL,
        token TEXT NOT NULL,
        day INTEGER NOT NULL,
        PRIMARY KEY (scope, token)
    ) WITHOUT ROWID;
";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushRecord {
    /// A mailbox address, or a group reader's scope.
    pub scope: String,
    pub token: String,
    /// The day it was last registered, counted from the Unix epoch.
    pub day: u64,
}

pub struct PushJournal {
    connection: Connection,
}

impl PushJournal {
    pub fn open(dir: &Path) -> Result<Self, DurableError> {
        let path = dir.join(PUSH_DATABASE);
        owner_only(&path)?;
        let mut connection = open(&path)?;
        connection.query_row("PRAGMA secure_delete = ON", [], |_| Ok(()))?;
        migrate(&mut connection, PUSH_SCHEMA, PUSH_SCHEMA_VERSION)?;
        Ok(Self { connection })
    }

    /// Deletes the database of a relay that no longer has a push gateway.
    pub fn remove(dir: &Path) -> Result<(), DurableError> {
        let database = dir.join(PUSH_DATABASE);
        for suffix in ["", "-wal", "-shm"] {
            let mut path = database.clone().into_os_string();
            path.push(suffix);
            match std::fs::remove_file(PathBuf::from(path)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Every registration, the longest without renewal first.
    pub fn load(&self) -> Result<Vec<PushRecord>, DurableError> {
        self.connection
            .prepare("SELECT scope, token, day FROM registrations ORDER BY day, scope, token")?
            .query_map([], |row| {
                Ok(PushRecord {
                    scope: row.get(0)?,
                    token: row.get(1)?,
                    day: from_sql(row.get(2)?),
                })
            })?
            .collect::<Result<_, _>>()
            .map_err(DurableError::from)
    }

    pub fn save(&self, record: &PushRecord) -> Result<(), DurableError> {
        self.connection.execute(
            "INSERT INTO registrations (scope, token, day) VALUES (?1, ?2, ?3)
             ON CONFLICT (scope, token) DO UPDATE SET day = excluded.day",
            params![record.scope, record.token, to_sql(record.day)],
        )?;
        Ok(())
    }

    pub fn delete(&self, scope: &str, token: &str) -> Result<(), DurableError> {
        self.connection.execute(
            "DELETE FROM registrations WHERE scope = ?1 AND token = ?2",
            params![scope, token],
        )?;
        self.empty_log()
    }

    /// Deletes every registration last renewed before `day`.
    pub fn delete_before(&self, day: u64) -> Result<(), DurableError> {
        self.connection.execute(
            "DELETE FROM registrations WHERE day < ?1",
            params![to_sql(day)],
        )?;
        self.empty_log()
    }

    fn empty_log(&self) -> Result<(), DurableError> {
        self.connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

/// Creates the file, or tightens one that exists. SQLite gives its log files
/// the database's permissions.
fn owner_only(path: &Path) -> Result<(), DurableError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        let file = options.open(path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    options.open(path)?;
    Ok(())
}
