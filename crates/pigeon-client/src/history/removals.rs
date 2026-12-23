// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What waits to be deleted from the store.

use rusqlite::params;

use super::HistoryError;
use super::fact::FactId;
use super::rows::Rows;
use super::seal::EntryName;
use super::store::MediaId;

/// Something to delete from the store at the next sync.
pub(super) enum Removal {
    Fact(FactId),
    /// An entry whose key is gone, so only its name is known.
    Entry(EntryName),
    Media(MediaId),
}

impl Removal {
    fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Fact(id) => [&[1], id.0.as_slice()].concat(),
            Self::Entry(name) => [&[2], name.0.as_slice()].concat(),
            Self::Media(id) => [&[3], id.as_slice()].concat(),
        }
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        Some(match bytes.split_first()? {
            (1, id) => Self::Fact(FactId(id.try_into().ok()?)),
            (2, name) => Self::Entry(EntryName(name.try_into().ok()?)),
            (3, id) => Self::Media(id.try_into().ok()?),
            _ => return None,
        })
    }
}

impl Rows<'_> {
    /// `message` is what the removal goes with, if anything.
    pub(super) fn queue_removal(
        &self,
        removal: &Removal,
        message: Option<FactId>,
    ) -> Result<(), HistoryError> {
        self.db
            .prepare_cached(
                "INSERT OR IGNORE INTO removals (tag, bytes, about) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![
                self.removal_tag(removal),
                self.keys.seal_local("removal", &removal.to_bytes())?,
                message.map(|message| self.removals_of(message)),
            ])?;
        Ok(())
    }

    fn removal_tag(&self, removal: &Removal) -> [u8; 16] {
        self.keys.tag("removal", &[&removal.to_bytes()])
    }

    fn removals_of(&self, message: FactId) -> [u8; 16] {
        self.keys.tag("removals of", &[&message.0])
    }

    /// Up to `limit` queued removals, each with the row that holds it.
    pub(super) fn removals(&self, limit: usize) -> Result<Vec<(i64, Removal)>, HistoryError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT rowid, bytes FROM removals ORDER BY rowid LIMIT ?1")?;
        let rows = statement.query_map([limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut removals = Vec::new();
        for row in rows {
            let (id, sealed) = row?;
            let removal = self
                .keys
                .open_local("removal", &sealed)
                .and_then(|bytes| Removal::from_bytes(&bytes))
                .ok_or(HistoryError::Corrupt("a queued removal"))?;
            removals.push((id, removal));
        }
        Ok(removals)
    }

    pub(super) fn forget_removals(&self) -> Result<(), HistoryError> {
        self.db.execute("DELETE FROM removals", [])?;
        Ok(())
    }

    pub(super) fn removal_done(&self, id: i64) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM removals WHERE rowid = ?1")?
            .execute([id])?;
        Ok(())
    }

    /// Forgets what was to be removed from the store with `message`. Returns
    /// whether that was more than the message itself.
    pub(super) fn keep_in_store(&self, message: FactId) -> Result<bool, HistoryError> {
        let itself = self.removal_tag(&Removal::Fact(message));
        let others = self
            .db
            .prepare_cached("DELETE FROM removals WHERE about = ?1 AND tag <> ?2")?
            .execute(params![self.removals_of(message), itself])?;
        self.db
            .prepare_cached("DELETE FROM removals WHERE tag = ?1")?
            .execute([itself])?;
        Ok(others > 0)
    }
}
