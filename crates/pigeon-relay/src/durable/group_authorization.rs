// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A group's authorization on disk, the only place its public keys are kept.
//! The store writes keys once, when a registration or a replacement brings
//! them, and reads one back when a client answers a challenge with it.

use rusqlite::{params, OptionalExtension, Transaction};

use super::group::{CapabilityRecord, GroupJournal};
use super::{public_key, to_sql, DurableError};
use crate::signing::PublicKey;

pub struct GroupAuthorization {
    pub authorization_generation: u64,
    pub next_sequence: u64,
    pub revoked_at: Option<u64>,
    pub registered_at: u64,
    pub last_activity_at: u64,
    pub coordinator_active: bool,
    pub cursors: Vec<([u8; 32], u64)>,
    pub replaced: Vec<ReplacedAt>,
    pub first_live_sequence: u64,
}

/// When a replacement retired a capability.
pub struct ReplacedAt {
    pub capability_id: [u8; 32],
    pub replaced_at: u64,
    pub replaced_generation: u64,
}

impl GroupJournal {
    /// The key of a current or replaced capability of an active group.
    pub fn active_capability(
        &self,
        coordination_id: &[u8; 32],
        capability_id: &[u8; 32],
    ) -> Result<Option<PublicKey>, DurableError> {
        let key: Option<Vec<u8>> = self
            .connection
            .prepare_cached(
                "SELECT public_key FROM capabilities
                     WHERE coordination_id = ?1 AND capability_id = ?2
                 UNION ALL
                 SELECT public_key FROM replaced_capabilities
                     WHERE coordination_id = ?1 AND capability_id = ?2
                 LIMIT 1",
            )?
            .query_row(
                params![coordination_id.as_slice(), capability_id.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        key.map(|bytes| public_key(bytes, "capability key"))
            .transpose()
    }

    pub fn register(
        &mut self,
        coordination_id: &[u8; 32],
        permanent_controller: &PublicKey,
        group: &GroupAuthorization,
        capabilities: &[CapabilityRecord],
    ) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO groups (coordination_id, permanent_controller_public_key,
                                 authorization_generation, next_sequence, revoked_at,
                                 registered_at, coordinator_active, last_activity_at, inactive)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
            params![
                coordination_id.as_slice(),
                permanent_controller.as_bytes().as_slice(),
                to_sql(group.authorization_generation),
                to_sql(group.next_sequence),
                group.revoked_at.map(to_sql),
                to_sql(group.registered_at),
                group.coordinator_active,
                to_sql(group.last_activity_at),
            ],
        )?;
        insert_capabilities(&transaction, coordination_id, capabilities)?;
        transaction.commit()?;
        Ok(())
    }

    /// Writes everything but the keys a group already has. `capabilities` is
    /// the new set when a replacement brought one.
    pub fn sync_authorization(
        &mut self,
        coordination_id: &[u8; 32],
        group: &GroupAuthorization,
        capabilities: Option<&[CapabilityRecord]>,
    ) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "UPDATE groups SET authorization_generation = ?2, next_sequence = ?3,
                 revoked_at = ?4, registered_at = ?5, coordinator_active = ?6,
                 last_activity_at = ?7, inactive = 0
             WHERE coordination_id = ?1",
            params![
                coordination_id.as_slice(),
                to_sql(group.authorization_generation),
                to_sql(group.next_sequence),
                group.revoked_at.map(to_sql),
                to_sql(group.registered_at),
                group.coordinator_active,
                to_sql(group.last_activity_at),
            ],
        )?;
        sync_replaced(&transaction, coordination_id, &group.replaced)?;
        if let Some(capabilities) = capabilities {
            transaction.execute(
                "DELETE FROM capabilities WHERE coordination_id = ?1",
                params![coordination_id.as_slice()],
            )?;
            insert_capabilities(&transaction, coordination_id, capabilities)?;
        } else {
            let mut update = transaction.prepare_cached(
                "UPDATE capabilities SET cursor = ?3
                 WHERE coordination_id = ?1 AND capability_id = ?2 AND cursor != ?3",
            )?;
            for (capability_id, cursor) in &group.cursors {
                update.execute(params![
                    coordination_id.as_slice(),
                    capability_id.as_slice(),
                    to_sql(*cursor),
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
}

fn insert_capabilities(
    transaction: &Transaction<'_>,
    coordination_id: &[u8; 32],
    capabilities: &[CapabilityRecord],
) -> Result<(), DurableError> {
    let mut insert = transaction.prepare_cached(
        "INSERT INTO capabilities (coordination_id, capability_id, public_key,
                                   can_append, can_read, can_control, cursor)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for capability in capabilities {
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
    Ok(())
}

/// Drops replaced capabilities that are no longer kept, then moves the newly
/// retired ones, whose keys are still in `capabilities`, across.
fn sync_replaced(
    transaction: &Transaction<'_>,
    coordination_id: &[u8; 32],
    replaced: &[ReplacedAt],
) -> Result<(), DurableError> {
    let stored = transaction
        .prepare_cached(
            "SELECT capability_id FROM replaced_capabilities WHERE coordination_id = ?1",
        )?
        .query_map(params![coordination_id.as_slice()], |row| row.get(0))?
        .collect::<Result<Vec<Vec<u8>>, _>>()?;
    for id in stored {
        if !replaced.iter().any(|kept| kept.capability_id[..] == id) {
            transaction.execute(
                "DELETE FROM replaced_capabilities
                 WHERE coordination_id = ?1 AND capability_id = ?2",
                params![coordination_id.as_slice(), id],
            )?;
        }
    }
    let mut retire = transaction.prepare_cached(
        "INSERT OR IGNORE INTO replaced_capabilities
             (coordination_id, capability_id, public_key, replaced_at, replaced_generation)
         SELECT coordination_id, capability_id, public_key, ?3, ?4 FROM capabilities
             WHERE coordination_id = ?1 AND capability_id = ?2",
    )?;
    for retired in replaced {
        retire.execute(params![
            coordination_id.as_slice(),
            retired.capability_id.as_slice(),
            to_sql(retired.replaced_at),
            to_sql(retired.replaced_generation),
        ])?;
    }
    Ok(())
}
