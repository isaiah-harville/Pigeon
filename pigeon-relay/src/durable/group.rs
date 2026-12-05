// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::coordinator::COORDINATOR_DATABASE;
use super::group_schema::{GROUP_SCHEMA, GROUP_SCHEMA_VERSION, GROUP_UPGRADES};
use super::{fixed, from_sql, migrate, open, public_key, to_sql, DurableError};
use crate::signing::PublicKey;

pub const GROUP_DATABASE: &str = "groups.sqlite3";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilityRecord {
    pub capability_id: [u8; 32],
    pub public_key: PublicKey,
    pub can_append: bool,
    pub can_read: bool,
    pub can_control: bool,
    pub cursor: u64,
}

/// A capability a replacement retired, kept so it can still read the
/// coordinator log for a bounded time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplacedCapabilityRecord {
    pub capability_id: [u8; 32],
    pub public_key: PublicKey,
    pub replaced_at: u64,
    pub replaced_generation: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EntryRecord {
    pub sequence: u64,
    pub ciphertext: Vec<u8>,
    pub timestamp: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupRecord {
    pub coordination_id: [u8; 32],
    pub permanent_controller_public_key: PublicKey,
    pub authorization_generation: u64,
    pub next_sequence: u64,
    pub revoked_at: Option<u64>,
    pub registered_at: u64,
    pub last_activity_at: u64,
    pub coordinator_active: bool,
    pub capabilities: Vec<CapabilityRecord>,
    pub replaced: Vec<ReplacedCapabilityRecord>,
    pub entries: Vec<EntryRecord>,
}

pub struct GroupAuthorization<'a> {
    pub permanent_controller_public_key: PublicKey,
    pub authorization_generation: u64,
    pub next_sequence: u64,
    pub revoked_at: Option<u64>,
    pub registered_at: u64,
    pub last_activity_at: u64,
    pub coordinator_active: bool,
    pub capabilities: &'a [CapabilityRecord],
    pub replaced: &'a [ReplacedCapabilityRecord],
    pub first_live_sequence: u64,
}

const GROUP_COLUMNS: &str = "coordination_id, permanent_controller_public_key, \
    authorization_generation, next_sequence, revoked_at, registered_at, coordinator_active, \
    last_activity_at";

/// Reads a `GROUP_COLUMNS` row. Capabilities and entries are loaded separately.
fn group_from_row(row: &Row<'_>) -> Result<GroupRecord, DurableError> {
    Ok(GroupRecord {
        coordination_id: fixed(row.get(0)?, "group id")?,
        permanent_controller_public_key: public_key(row.get(1)?, "controller key")?,
        authorization_generation: from_sql(row.get(2)?),
        next_sequence: from_sql(row.get(3)?),
        revoked_at: row.get::<_, Option<i64>>(4)?.map(from_sql),
        registered_at: from_sql(row.get(5)?),
        coordinator_active: row.get(6)?,
        last_activity_at: from_sql(row.get(7)?),
        capabilities: Vec::new(),
        replaced: Vec::new(),
        entries: Vec::new(),
    })
}

pub struct GroupJournal {
    connection: Connection,
}

impl GroupJournal {
    pub fn open(dir: &Path) -> Result<Self, DurableError> {
        let mut connection = open(&dir.join(GROUP_DATABASE))?;
        upgrade_legacy_group_schema(&mut connection)?;
        migrate(&mut connection, GROUP_SCHEMA, GROUP_SCHEMA_VERSION)?;
        Ok(Self { connection })
    }

    pub fn load(&self, cutoff: u64) -> Result<Vec<GroupRecord>, DurableError> {
        let mut groups = Vec::new();
        let mut statement = self.connection.prepare(&format!(
            "SELECT {GROUP_COLUMNS} FROM groups
             WHERE inactive = 0
               AND (revoked_at IS NULL OR revoked_at >= ?1)
             ORDER BY coordination_id"
        ))?;
        let mut rows = statement.query(params![to_sql(cutoff)])?;
        while let Some(row) = rows.next()? {
            groups.push(group_from_row(row)?);
        }
        for group in &mut groups {
            self.load_group_contents(group, cutoff)?;
        }
        Ok(groups)
    }

    fn load_group_contents(
        &self,
        group: &mut GroupRecord,
        cutoff: u64,
    ) -> Result<(), DurableError> {
        let mut capabilities = self.connection.prepare_cached(
            "SELECT capability_id, public_key, can_append, can_read, can_control, cursor
                 FROM capabilities WHERE coordination_id = ?1",
        )?;
        let mut rows = capabilities.query(params![group.coordination_id.as_slice()])?;
        while let Some(row) = rows.next()? {
            group.capabilities.push(CapabilityRecord {
                capability_id: fixed(row.get(0)?, "capability id")?,
                public_key: public_key(row.get(1)?, "capability key")?,
                can_append: row.get(2)?,
                can_read: row.get(3)?,
                can_control: row.get(4)?,
                cursor: from_sql(row.get(5)?),
            });
        }
        let mut replaced = self.connection.prepare_cached(
            "SELECT capability_id, public_key, replaced_at, replaced_generation
                 FROM replaced_capabilities WHERE coordination_id = ?1",
        )?;
        let mut rows = replaced.query(params![group.coordination_id.as_slice()])?;
        while let Some(row) = rows.next()? {
            group.replaced.push(ReplacedCapabilityRecord {
                capability_id: fixed(row.get(0)?, "replaced capability id")?,
                public_key: public_key(row.get(1)?, "replaced capability key")?,
                replaced_at: from_sql(row.get(2)?),
                replaced_generation: from_sql(row.get(3)?),
            });
        }
        let mut entries = self.connection.prepare_cached(
            "SELECT sequence, ciphertext, timestamp FROM entries
                 WHERE coordination_id = ?1 AND timestamp >= ?2 ORDER BY sequence",
        )?;
        let mut rows = entries.query(params![group.coordination_id.as_slice(), to_sql(cutoff)])?;
        while let Some(row) = rows.next()? {
            group.entries.push(EntryRecord {
                sequence: from_sql(row.get(0)?),
                ciphertext: row.get(1)?,
                timestamp: from_sql(row.get(2)?),
            });
        }
        Ok(())
    }

    pub fn contains_group(&self, coordination_id: &[u8; 32]) -> Result<bool, DurableError> {
        Ok(self
            .connection
            .query_row(
                "SELECT 1 FROM groups WHERE coordination_id = ?1",
                params![coordination_id.as_slice()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn inactive_ciphertext_bytes(&self) -> Result<usize, DurableError> {
        let bytes: i64 = self.connection.query_row(
            "SELECT COALESCE(SUM(LENGTH(e.ciphertext)), 0) FROM entries e
             JOIN groups g USING (coordination_id) WHERE g.inactive = 1",
            [],
            |row| row.get(0),
        )?;
        usize::try_from(bytes)
            .map_err(|_| DurableError::Corrupt("invalid inactive ciphertext bytes"))
    }

    pub fn inactive_capability(
        &self,
        coordination_id: &[u8; 32],
        capability_id: &[u8; 32],
    ) -> Result<Option<PublicKey>, DurableError> {
        let key: Option<Vec<u8>> = self
            .connection
            .query_row(
                "SELECT c.public_key FROM capabilities c JOIN groups g USING (coordination_id)
             WHERE c.coordination_id = ?1 AND c.capability_id = ?2
               AND g.inactive = 1 AND g.revoked_at IS NULL",
                params![coordination_id.as_slice(), capability_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        key.map(|bytes| public_key(bytes, "inactive capability key"))
            .transpose()
    }

    pub fn inactive_group(
        &self,
        coordination_id: &[u8; 32],
    ) -> Result<Option<GroupRecord>, DurableError> {
        let mut group = self
            .connection
            .query_row(
                &format!(
                    "SELECT {GROUP_COLUMNS} FROM groups WHERE coordination_id = ?1 AND inactive = 1"
                ),
                params![coordination_id.as_slice()],
                |row| Ok(group_from_row(row)),
            )
            .optional()?
            .transpose()?;
        if let Some(group) = group.as_mut() {
            self.load_group_contents(group, u64::MAX)?;
        }
        Ok(group)
    }

    pub fn reactivate(
        &mut self,
        coordination_id: &[u8; 32],
        now: u64,
        cutoff: u64,
    ) -> Result<GroupRecord, DurableError> {
        let transaction = self.connection.transaction()?;
        let changed = transaction.execute(
            "UPDATE groups SET inactive = 0, last_activity_at = ?2
             WHERE coordination_id = ?1 AND inactive = 1 AND revoked_at IS NULL",
            params![coordination_id.as_slice(), to_sql(now)],
        )?;
        if changed != 1 {
            return Err(DurableError::Corrupt("inactive group disappeared"));
        }
        transaction.commit()?;
        let mut group = self.connection.query_row(
            &format!("SELECT {GROUP_COLUMNS} FROM groups WHERE coordination_id = ?1"),
            params![coordination_id.as_slice()],
            |row| Ok(group_from_row(row)),
        )??;
        self.load_group_contents(&mut group, cutoff)?;
        Ok(group)
    }

    pub fn mark_inactive(&mut self, coordination_id: &[u8; 32]) -> Result<(), DurableError> {
        let changed = self.connection.execute(
            "UPDATE groups SET inactive = 1 WHERE coordination_id = ?1 AND inactive = 0",
            params![coordination_id.as_slice()],
        )?;
        if changed != 1 {
            return Err(DurableError::Corrupt("active group disappeared"));
        }
        Ok(())
    }

    pub fn touch(&mut self, coordination_id: &[u8; 32], now: u64) -> Result<(), DurableError> {
        self.connection.execute(
            "UPDATE groups SET last_activity_at = ?2 WHERE coordination_id = ?1",
            params![coordination_id.as_slice(), to_sql(now)],
        )?;
        Ok(())
    }

    pub fn retired_controller(
        &self,
        coordination_id: &[u8; 32],
    ) -> Result<Option<(PublicKey, bool)>, DurableError> {
        let stored: Option<(Vec<u8>, bool)> = self
            .connection
            .query_row(
                "SELECT permanent_controller_public_key, terminal FROM retired_groups
                 WHERE coordination_id = ?1",
                params![coordination_id.as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        stored
            .map(|(bytes, terminal)| Ok((public_key(bytes, "retired controller key")?, terminal)))
            .transpose()
    }

    pub fn sync_authorization(
        &mut self,
        coordination_id: &[u8; 32],
        group: &GroupAuthorization<'_>,
    ) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO groups (coordination_id, permanent_controller_public_key,
                                 authorization_generation, next_sequence, revoked_at,
                                 registered_at, coordinator_active, last_activity_at, inactive)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)
             ON CONFLICT (coordination_id) DO UPDATE SET
                 permanent_controller_public_key = excluded.permanent_controller_public_key,
                 authorization_generation = excluded.authorization_generation,
                 next_sequence = excluded.next_sequence,
                 revoked_at = excluded.revoked_at,
                 registered_at = excluded.registered_at,
                 coordinator_active = excluded.coordinator_active,
                 last_activity_at = excluded.last_activity_at,
                 inactive = 0",
            params![
                coordination_id.as_slice(),
                group.permanent_controller_public_key.as_bytes().as_slice(),
                to_sql(group.authorization_generation),
                to_sql(group.next_sequence),
                group.revoked_at.map(to_sql),
                to_sql(group.registered_at),
                group.coordinator_active,
                to_sql(group.last_activity_at),
            ],
        )?;
        transaction.execute(
            "DELETE FROM capabilities WHERE coordination_id = ?1",
            params![coordination_id.as_slice()],
        )?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO capabilities (coordination_id, capability_id, public_key,
                                           can_append, can_read, can_control, cursor)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for capability in group.capabilities {
                insert.execute(params![
                    coordination_id.as_slice(),
                    capability.capability_id.as_slice(),
                    capability.public_key.as_bytes().as_slice(),
                    capability.can_append,
                    capability.can_read,
                    capability.can_control,
                    to_sql(capability.cursor),
                ])?;
            }
        }
        transaction.execute(
            "DELETE FROM replaced_capabilities WHERE coordination_id = ?1",
            params![coordination_id.as_slice()],
        )?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO replaced_capabilities (coordination_id, capability_id, public_key,
                                                    replaced_at, replaced_generation)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for replaced in group.replaced {
                insert.execute(params![
                    coordination_id.as_slice(),
                    replaced.capability_id.as_slice(),
                    replaced.public_key.as_bytes().as_slice(),
                    to_sql(replaced.replaced_at),
                    to_sql(replaced.replaced_generation),
                ])?;
            }
        }
        transaction.execute(
            "DELETE FROM entries WHERE coordination_id = ?1 AND sequence < ?2",
            params![
                coordination_id.as_slice(),
                to_sql(group.first_live_sequence)
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn append_entry(
        &mut self,
        coordination_id: &[u8; 32],
        next_sequence: u64,
        sequence: u64,
        ciphertext: &[u8],
        timestamp: u64,
    ) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "UPDATE groups SET next_sequence = ?2, last_activity_at = ?3 WHERE coordination_id = ?1",
            params![coordination_id.as_slice(), to_sql(next_sequence), to_sql(timestamp)],
        )?;
        transaction.execute(
            "INSERT INTO entries (coordination_id, sequence, ciphertext, timestamp)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                coordination_id.as_slice(),
                to_sql(sequence),
                ciphertext,
                to_sql(timestamp),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn expire(&mut self, cutoff: u64) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM entries WHERE timestamp < ?1",
            params![to_sql(cutoff)],
        )?;
        transaction.execute(
            "INSERT OR IGNORE INTO retired_groups
             (coordination_id, permanent_controller_public_key, terminal)
             SELECT coordination_id, permanent_controller_public_key,
                    revoked_at IS NOT NULL FROM groups
             WHERE revoked_at IS NOT NULL AND revoked_at < ?1",
            params![to_sql(cutoff)],
        )?;
        transaction.execute(
            "DELETE FROM groups WHERE revoked_at IS NOT NULL AND revoked_at < ?1",
            params![to_sql(cutoff)],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

/// Applies the schema upgrades up to the last pre-cutover version.
pub(super) fn upgrade_legacy_group_schema(connection: &mut Connection) -> Result<(), DurableError> {
    for (from_version, upgrade) in GROUP_UPGRADES {
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version == *from_version {
            let transaction = connection.transaction()?;
            transaction.execute_batch(upgrade)?;
            transaction.pragma_update(None, "user_version", from_version + 1)?;
            transaction.commit()?;
        }
    }
    Ok(())
}

/// Offline operator action for a registration with no queued ciphertext or
/// coordinator candidates. A retained coordinator log head is never deleted:
/// a future registration of the same ID must continue its signed chain.
pub fn reclaim_empty_group(dir: &Path, coordination_id: &[u8; 32]) -> Result<bool, DurableError> {
    let group_path = dir.join(GROUP_DATABASE);
    let coordinator_path = dir.join(COORDINATOR_DATABASE);
    if !group_path.exists() || !coordinator_path.exists() {
        return Err(DurableError::Corrupt("relay databases are missing"));
    }
    let mut coordinator = open(&coordinator_path)?;
    let group = GroupJournal::open(dir)?.connection;
    let transaction = coordinator.transaction()?;
    let candidate_count: i64 = transaction.query_row(
        "SELECT COUNT(*) FROM candidates WHERE coordination_id = ?1",
        params![coordination_id.as_slice()],
        |row| row.get(0),
    )?;
    if candidate_count != 0 {
        return Ok(false);
    }
    let entry_count: i64 = group.query_row(
        "SELECT COUNT(*) FROM entries WHERE coordination_id = ?1",
        params![coordination_id.as_slice()],
        |row| row.get(0),
    )?;
    if entry_count != 0 {
        return Ok(false);
    }
    group.execute(
        "INSERT OR IGNORE INTO retired_groups
         (coordination_id, permanent_controller_public_key, terminal)
         SELECT coordination_id, permanent_controller_public_key,
                revoked_at IS NOT NULL FROM groups
         WHERE coordination_id = ?1",
        params![coordination_id.as_slice()],
    )?;
    let removed = group.execute(
        "DELETE FROM groups WHERE coordination_id = ?1",
        params![coordination_id.as_slice()],
    )?;
    transaction.commit()?;
    Ok(removed != 0)
}
