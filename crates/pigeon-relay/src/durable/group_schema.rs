// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The group database schema and the upgrades that bring older databases to it.

/// Version 6 is the post-quantum cutover (see `cutover`): the tables are
/// unchanged, but every capability and controller key is ML-DSA-65.
pub(super) const POST_QUANTUM_GROUP_SCHEMA_VERSION: i64 = 6;

/// Version 7 keeps replaced capabilities.
pub(super) const GROUP_SCHEMA_VERSION: i64 = 7;

pub(super) const GROUP_SCHEMA: &str = "
    CREATE TABLE groups (
        coordination_id BLOB PRIMARY KEY NOT NULL,
        permanent_controller_public_key BLOB NOT NULL,
        authorization_generation INTEGER NOT NULL,
        next_sequence INTEGER NOT NULL,
        revoked_at INTEGER,
        registered_at INTEGER NOT NULL,
        coordinator_active INTEGER NOT NULL,
        last_activity_at INTEGER NOT NULL,
        inactive INTEGER NOT NULL DEFAULT 0
    ) WITHOUT ROWID;
    CREATE TABLE capabilities (
        coordination_id BLOB NOT NULL
            REFERENCES groups(coordination_id) ON DELETE CASCADE,
        capability_id BLOB NOT NULL,
        public_key BLOB NOT NULL,
        can_append INTEGER NOT NULL,
        can_read INTEGER NOT NULL,
        can_control INTEGER NOT NULL,
        cursor INTEGER NOT NULL,
        PRIMARY KEY (coordination_id, capability_id)
    ) WITHOUT ROWID;
    CREATE TABLE replaced_capabilities (
        coordination_id BLOB NOT NULL
            REFERENCES groups(coordination_id) ON DELETE CASCADE,
        capability_id BLOB NOT NULL,
        public_key BLOB NOT NULL,
        replaced_at INTEGER NOT NULL,
        replaced_generation INTEGER NOT NULL,
        PRIMARY KEY (coordination_id, capability_id)
    ) WITHOUT ROWID;
    CREATE TABLE entries (
        coordination_id BLOB NOT NULL
            REFERENCES groups(coordination_id) ON DELETE CASCADE,
        sequence INTEGER NOT NULL,
        ciphertext BLOB NOT NULL,
        timestamp INTEGER NOT NULL,
        PRIMARY KEY (coordination_id, sequence)
    );
    CREATE INDEX entries_by_timestamp ON entries(timestamp);
    CREATE TABLE retired_groups (
        coordination_id BLOB PRIMARY KEY NOT NULL,
        permanent_controller_public_key BLOB NOT NULL,
        terminal INTEGER NOT NULL
    ) WITHOUT ROWID;
";

/// In-place upgrades for databases created by earlier relays, applied in order.
/// Each entry upgrades `user_version` from its first element to the next one;
/// `cutover` moves version 5 to 6. Deployed databases depend on every step, so
/// none is ever removed.
pub(super) const GROUP_UPGRADES: &[(i64, &str)] = &[
    (
        1,
        "ALTER TABLE groups ADD COLUMN registered_at INTEGER NOT NULL DEFAULT 0;
         UPDATE groups SET registered_at = unixepoch();",
    ),
    // Rows from schema version 2 may already have signed coordinator
    // receipts, so they default to active until an operator reclaims them.
    (
        2,
        "ALTER TABLE groups ADD COLUMN coordinator_active INTEGER NOT NULL DEFAULT 1;",
    ),
    (
        3,
        "CREATE TABLE retired_groups (
            coordination_id BLOB PRIMARY KEY NOT NULL,
            permanent_controller_public_key BLOB NOT NULL,
            terminal INTEGER NOT NULL
        ) WITHOUT ROWID;",
    ),
    (
        4,
        "ALTER TABLE groups ADD COLUMN last_activity_at INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE groups ADD COLUMN inactive INTEGER NOT NULL DEFAULT 0;
         UPDATE groups SET last_activity_at = unixepoch();",
    ),
    (
        6,
        "CREATE TABLE replaced_capabilities (
            coordination_id BLOB NOT NULL
                REFERENCES groups(coordination_id) ON DELETE CASCADE,
            capability_id BLOB NOT NULL,
            public_key BLOB NOT NULL,
            replaced_at INTEGER NOT NULL,
            replaced_generation INTEGER NOT NULL,
            PRIMARY KEY (coordination_id, capability_id)
        ) WITHOUT ROWID;",
    ),
];

/// The schema as of version 6, before replaced capabilities were kept.
#[cfg(test)]
pub(super) fn post_quantum_schema() -> String {
    let start = GROUP_SCHEMA
        .find("CREATE TABLE replaced_capabilities")
        .unwrap();
    let end = start + GROUP_SCHEMA[start..].find("WITHOUT ROWID;").unwrap() + 14;
    format!("{}{}", &GROUP_SCHEMA[..start], &GROUP_SCHEMA[end..])
}

#[cfg(test)]
mod tests {
    use rusqlite::{params, Connection};
    use tempfile::tempdir;

    use super::{post_quantum_schema, GROUP_SCHEMA, GROUP_SCHEMA_VERSION};
    use crate::durable::group::upgrade_legacy_group_schema;
    use crate::durable::{GroupJournal, GROUP_DATABASE};

    #[test]
    fn a_post_quantum_database_gains_replaced_capabilities_and_keeps_its_groups() {
        let directory = tempdir().unwrap();
        let path = directory.path().join(GROUP_DATABASE);
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch(&post_quantum_schema()).unwrap();
        connection
            .execute(
                "INSERT INTO groups (coordination_id, permanent_controller_public_key,
                     authorization_generation, next_sequence, revoked_at, registered_at,
                     coordinator_active, last_activity_at)
                 VALUES (?1, ?2, 3, 1, NULL, 1, 0, 1)",
                params![[9_u8; 32].as_slice(), [1_u8; 32].as_slice()],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 6).unwrap();
        drop(connection);

        drop(GroupJournal::open(directory.path()).unwrap());
        let connection = Connection::open(&path).unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, GROUP_SCHEMA_VERSION);
        let (groups, replaced): (i64, i64) = connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM groups),
                        (SELECT COUNT(*) FROM replaced_capabilities)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((groups, replaced), (1, 0));
    }

    #[test]
    fn legacy_group_migration_preserves_existing_authorization() {
        let directory = tempdir().unwrap();
        let path = directory.path().join(GROUP_DATABASE);
        let connection = Connection::open(&path).unwrap();
        let legacy_schema = GROUP_SCHEMA.replace(
            ",\n        registered_at INTEGER NOT NULL,\n        coordinator_active INTEGER NOT NULL,\n        last_activity_at INTEGER NOT NULL,\n        inactive INTEGER NOT NULL DEFAULT 0",
            "",
        );
        let legacy_schema = legacy_schema.replace(
            "    CREATE TABLE retired_groups (\n        coordination_id BLOB PRIMARY KEY NOT NULL,\n        permanent_controller_public_key BLOB NOT NULL,\n        terminal INTEGER NOT NULL\n    ) WITHOUT ROWID;\n",
            "",
        );
        connection.execute_batch(&legacy_schema).unwrap();
        connection
            .execute(
                "INSERT INTO groups (coordination_id, permanent_controller_public_key,
             authorization_generation, next_sequence, revoked_at) VALUES (?1, ?2, 0, 1, NULL)",
                params![[9_u8; 32].as_slice(), [1_u8; 32].as_slice()],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 1).unwrap();
        drop(connection);

        let mut connection = Connection::open(&path).unwrap();
        upgrade_legacy_group_schema(&mut connection).unwrap();
        let (registered_at, coordinator_active, last_activity_at, inactive): (i64, bool, i64, bool) = connection
            .query_row(
                "SELECT registered_at, coordinator_active, last_activity_at, inactive FROM groups WHERE coordination_id = ?1",
                params![[9_u8; 32].as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert!(registered_at > 0);
        assert!(coordinator_active);
        assert!(last_activity_at > 0);
        assert!(!inactive);
    }
}
