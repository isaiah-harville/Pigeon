// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};

use super::{Blob, Config, PutError, Scope};
use crate::durable::{self, DurableError, fail_stop};
use crate::limits::MAX_GROUP_CAPABILITIES;
use crate::quota::{Budget, Demand};
use crate::source::Source;

pub(crate) const BLOB_DATABASE: &str = "blobs.sqlite3";
const BLOB_SCHEMA_VERSION: i64 = 1;
const SCHEMA: &str = "
    CREATE TABLE blobs (
        locator BLOB NOT NULL UNIQUE,
        scope_kind INTEGER NOT NULL,
        scope_id BLOB NOT NULL,
        size INTEGER NOT NULL,
        blob BLOB NOT NULL,
        remaining_fetches INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    );
    CREATE INDEX blobs_by_expiry ON blobs(expires_at);
";

/// Each reader may fetch a blob this many times, so a reader whose connection
/// drops mid-reply can retry.
const FETCHES_PER_READER: u32 = 3;

const MAILBOX_SCOPE: i64 = 0;
const GROUP_SCOPE: i64 = 1;

impl Scope {
    fn kind(&self) -> i64 {
        match self {
            Self::Mailbox(_) => MAILBOX_SCOPE,
            Self::Group(_) => GROUP_SCOPE,
        }
    }

    fn id(&self) -> &[u8; 32] {
        match self {
            Self::Mailbox(id) | Self::Group(id) => id,
        }
    }

    fn from_row(kind: i64, id: Vec<u8>) -> Result<Self, DurableError> {
        let id = id
            .try_into()
            .map_err(|_| DurableError::Corrupt("blob scope id"))?;
        match kind {
            MAILBOX_SCOPE => Ok(Self::Mailbox(id)),
            GROUP_SCOPE => Ok(Self::Group(id)),
            _ => Err(DurableError::Corrupt("blob scope kind")),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Usage {
    blobs: usize,
    bytes: u64,
}

/// Quota usage is counted once from disk at open and kept in memory after,
/// so a put never sums the table.
pub struct Store {
    connection: Connection,
    config: Config,
    usage: HashMap<Scope, Usage>,
    total_bytes: u64,
}

#[derive(Clone)]
pub struct Service(Arc<Mutex<Store>>);

impl Service {
    pub fn open(dir: &Path, config: Config, now: u64) -> Result<Self, DurableError> {
        Ok(Self(Arc::new(Mutex::new(Store::open(dir, config, now)?))))
    }

    pub fn expire(&self, now: u64) {
        if let Err(error) = self.0.lock().unwrap().expire(now) {
            fail_stop(error);
        }
    }

    pub fn put(
        &self,
        source: &Source,
        scope: Scope,
        blob: &Blob,
        readers: u32,
        now: u64,
    ) -> Result<(), PutError> {
        let mut store = self.0.lock().unwrap();
        let demand = Demand {
            budget: Budget::BlobBytes,
            used: store.total_bytes,
            limit: store.config.max_total_bytes,
            amount: blob.bytes().len() as u64,
        };
        if !source.admit(&[demand]) {
            return Err(PutError::AtCapacity);
        }
        store.put(scope, blob, readers, now)
    }

    pub fn fetch(&self, locator: [u8; 32], now: u64) -> Option<Vec<u8>> {
        self.0.lock().unwrap().fetch(locator, now)
    }
}

impl Store {
    pub fn open(dir: &Path, config: Config, now: u64) -> Result<Self, DurableError> {
        let mut connection = durable::open(&dir.join(BLOB_DATABASE))?;
        durable::migrate(&mut connection, SCHEMA, BLOB_SCHEMA_VERSION)?;
        let mut store = Self {
            connection,
            config,
            usage: HashMap::new(),
            total_bytes: 0,
        };
        store.load_usage()?;
        store.expire(now)?;
        Ok(store)
    }

    /// Commits the blob before returning, so a `stored` reply means it survives
    /// a crash. A locator already stored changes nothing and charges nothing:
    /// the locator names the bytes, so a retry can only store the same blob.
    pub fn put(
        &mut self,
        scope: Scope,
        blob: &Blob,
        readers: u32,
        now: u64,
    ) -> Result<(), PutError> {
        if readers == 0 || readers as usize > MAX_GROUP_CAPABILITIES {
            return Err(PutError::Rejected);
        }
        if let Err(error) = self.expire(now) {
            fail_stop(error);
        }
        let stored = self
            .connection
            .query_row(
                "SELECT 1 FROM blobs WHERE locator = ?1",
                params![blob.locator().as_slice()],
                |_| Ok(()),
            )
            .optional()
            .unwrap_or_else(|error| fail_stop(error.into()));
        if stored.is_some() {
            return Ok(());
        }
        let size = blob.bytes().len() as u64;
        let usage = self.usage.get(&scope).copied().unwrap_or_default();
        if usage.blobs >= self.config.max_blobs_per_scope
            || usage.bytes.saturating_add(size) > self.config.max_scope_bytes
            || self.total_bytes.saturating_add(size) > self.config.max_total_bytes
        {
            return Err(PutError::AtCapacity);
        }
        self.connection
            .execute(
                "INSERT INTO blobs (locator, scope_kind, scope_id, size, blob,
                     remaining_fetches, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    blob.locator().as_slice(),
                    scope.kind(),
                    scope.id().as_slice(),
                    size as i64,
                    blob.bytes(),
                    i64::from(readers * FETCHES_PER_READER),
                    now.saturating_add(self.config.ttl_secs) as i64
                ],
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        let usage = self.usage.entry(scope).or_default();
        usage.blobs += 1;
        usage.bytes += size;
        self.total_bytes += size;
        Ok(())
    }

    /// Returns the blob and spends one of its fetches, deleting it with the
    /// last. Unknown, expired, and used-up locators all return `None`.
    pub fn fetch(&mut self, locator: [u8; 32], now: u64) -> Option<Vec<u8>> {
        let transaction = self
            .connection
            .transaction()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let found: Option<(Vec<u8>, i64, i64, Vec<u8>)> = transaction
            .query_row(
                "SELECT blob, remaining_fetches, scope_kind, scope_id FROM blobs
                 WHERE locator = ?1 AND expires_at > ?2",
                params![locator.as_slice(), now as i64],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let (blob, remaining, kind, id) = found?;
        let last = remaining <= 1;
        let statement = if last {
            "DELETE FROM blobs WHERE locator = ?1"
        } else {
            "UPDATE blobs SET remaining_fetches = remaining_fetches - 1 WHERE locator = ?1"
        };
        transaction
            .execute(statement, params![locator.as_slice()])
            .unwrap_or_else(|error| fail_stop(error.into()));
        transaction
            .commit()
            .unwrap_or_else(|error| fail_stop(error.into()));
        if last {
            let scope = Scope::from_row(kind, id).unwrap_or_else(|error| fail_stop(error));
            self.release(scope, blob.len() as u64);
        }
        Some(blob)
    }

    pub fn expire(&mut self, now: u64) -> Result<(), DurableError> {
        let expired = self
            .connection
            .prepare(
                "DELETE FROM blobs WHERE expires_at <= ?1
                 RETURNING scope_kind, scope_id, size",
            )?
            .query_map(params![now as i64], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (kind, id, size) in expired {
            self.release(Scope::from_row(kind, id)?, size as u64);
        }
        Ok(())
    }

    fn load_usage(&mut self) -> Result<(), DurableError> {
        let rows = self
            .connection
            .prepare(
                "SELECT scope_kind, scope_id, COUNT(*), SUM(size) FROM blobs
                 GROUP BY scope_kind, scope_id",
            )?
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (kind, id, blobs, bytes) in rows {
            let usage = Usage {
                blobs: blobs as usize,
                bytes: bytes as u64,
            };
            self.total_bytes += usage.bytes;
            self.usage.insert(Scope::from_row(kind, id)?, usage);
        }
        Ok(())
    }

    fn release(&mut self, scope: Scope, size: u64) {
        self.total_bytes = self.total_bytes.saturating_sub(size);
        if let Entry::Occupied(mut entry) = self.usage.entry(scope) {
            let usage = entry.get_mut();
            usage.blobs = usage.blobs.saturating_sub(1);
            usage.bytes = usage.bytes.saturating_sub(size);
            if usage.blobs == 0 {
                entry.remove();
            }
        }
    }

    #[cfg(test)]
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
}
