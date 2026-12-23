// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Welcome drops: one opaque MLS Welcome per add commit, deposited once by an
//! appending member under a random 256-bit locator and fetched by joiners who
//! present the locator. Drops live only on disk, in their own database, so the
//! post-quantum cutover never sees them.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};

use crate::durable::{self, DurableError, fail_stop};
use crate::limits::MAX_GROUP_CAPABILITIES;
use crate::quota::{Budget, Demand};
use crate::source::Source;

#[cfg(test)]
mod tests;

pub(crate) const WELCOME_DATABASE: &str = "welcome_drops.sqlite3";
const WELCOME_SCHEMA_VERSION: i64 = 1;
const SCHEMA: &str = "
    CREATE TABLE drops (
        locator BLOB PRIMARY KEY NOT NULL,
        coordination_id BLOB NOT NULL,
        welcome BLOB NOT NULL,
        remaining_fetches INTEGER NOT NULL,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX drops_by_expiry ON drops(expires_at);
    CREATE INDEX drops_by_group ON drops(coordination_id);
";

/// Each reader may fetch a drop this many times, so a joiner whose connection
/// drops mid-reply can retry.
const FETCHES_PER_READER: u32 = 3;

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub max_welcome_bytes: usize,
    pub max_per_group: usize,
    pub max_group_bytes: usize,
    pub max_total_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DepositError {
    AtCapacity,
    Rejected,
}

pub struct Store {
    connection: Connection,
    config: Config,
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

    pub fn deposit(
        &self,
        source: &Source,
        coordination_id: [u8; 32],
        locator: [u8; 32],
        welcome: &[u8],
        readers: u32,
        now: u64,
    ) -> Result<(), DepositError> {
        let mut store = self.0.lock().unwrap();
        if !source.admit(&[store.demand(welcome.len())]) {
            return Err(DepositError::AtCapacity);
        }
        store.deposit(coordination_id, locator, welcome, readers, now)
    }

    pub fn fetch(&self, locator: [u8; 32], now: u64) -> Option<Vec<u8>> {
        self.0.lock().unwrap().fetch(locator, now)
    }
}

impl Store {
    fn demand(&self, size: usize) -> Demand {
        let used = stored_bytes(&self.connection);
        Demand::new(
            Budget::WelcomeBytes,
            used,
            self.config.max_total_bytes,
            size,
        )
    }

    pub fn open(dir: &Path, config: Config, now: u64) -> Result<Self, DurableError> {
        let mut connection = durable::open(&dir.join(WELCOME_DATABASE))?;
        durable::migrate(&mut connection, SCHEMA, WELCOME_SCHEMA_VERSION)?;
        let mut store = Self { connection, config };
        store.expire(now)?;
        Ok(store)
    }

    /// Commits the drop before returning, so a `welcome_deposited` reply means
    /// the drop survives a crash. Resending the same drop for the same group
    /// changes nothing and charges no quota.
    pub fn deposit(
        &mut self,
        coordination_id: [u8; 32],
        locator: [u8; 32],
        welcome: &[u8],
        readers: u32,
        now: u64,
    ) -> Result<(), DepositError> {
        if welcome.is_empty()
            || welcome.len() > self.config.max_welcome_bytes
            || readers == 0
            || readers as usize > MAX_GROUP_CAPABILITIES
        {
            return Err(DepositError::Rejected);
        }
        if let Err(error) = self.expire(now) {
            fail_stop(error);
        }
        let transaction = self
            .connection
            .transaction()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let existing: Option<(Vec<u8>, bool)> = transaction
            .query_row(
                "SELECT coordination_id, welcome = ?2 FROM drops WHERE locator = ?1",
                params![locator.as_slice(), welcome],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap_or_else(|error| fail_stop(error.into()));
        if let Some((owner, identical)) = existing {
            return if owner == coordination_id && identical {
                Ok(())
            } else {
                Err(DepositError::Rejected)
            };
        }
        let (group_drops, group_bytes): (i64, i64) = transaction
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(welcome)), 0) FROM drops
                 WHERE coordination_id = ?1",
                params![coordination_id.as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        let total_bytes = stored_bytes(&transaction);
        if group_drops as usize >= self.config.max_per_group
            || (group_bytes as usize).saturating_add(welcome.len()) > self.config.max_group_bytes
            || total_bytes.saturating_add(welcome.len()) > self.config.max_total_bytes
        {
            return Err(DepositError::AtCapacity);
        }
        transaction
            .execute(
                "INSERT INTO drops (locator, coordination_id, welcome, remaining_fetches,
                     created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    locator.as_slice(),
                    coordination_id.as_slice(),
                    welcome,
                    i64::from(readers * FETCHES_PER_READER),
                    now as i64,
                    now.saturating_add(self.config.ttl_secs) as i64
                ],
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        transaction
            .commit()
            .unwrap_or_else(|error| fail_stop(error.into()));
        Ok(())
    }

    /// Returns the drop and spends one of its fetches, deleting it with the
    /// last. Unknown, expired, and used-up locators all return `None`.
    pub fn fetch(&mut self, locator: [u8; 32], now: u64) -> Option<Vec<u8>> {
        let transaction = self
            .connection
            .transaction()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let found: Option<(Vec<u8>, i64)> = transaction
            .query_row(
                "SELECT welcome, remaining_fetches FROM drops
                 WHERE locator = ?1 AND expires_at > ?2",
                params![locator.as_slice(), now as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let (welcome, remaining) = found?;
        let statement = if remaining <= 1 {
            "DELETE FROM drops WHERE locator = ?1"
        } else {
            "UPDATE drops SET remaining_fetches = remaining_fetches - 1 WHERE locator = ?1"
        };
        transaction
            .execute(statement, params![locator.as_slice()])
            .unwrap_or_else(|error| fail_stop(error.into()));
        transaction
            .commit()
            .unwrap_or_else(|error| fail_stop(error.into()));
        Some(welcome)
    }

    pub fn expire(&mut self, now: u64) -> Result<(), DurableError> {
        self.connection.execute(
            "DELETE FROM drops WHERE expires_at <= ?1",
            params![now as i64],
        )?;
        Ok(())
    }
}

fn stored_bytes(connection: &Connection) -> usize {
    let bytes: i64 = connection
        .query_row(
            "SELECT COALESCE(SUM(LENGTH(welcome)), 0) FROM drops",
            [],
            |row| row.get(0),
        )
        .unwrap_or_else(|error| fail_stop(error.into()));
    bytes as usize
}
