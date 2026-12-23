// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The SQLite database on this device. Every row is sealed under a key from
//! the open vault. The columns beside a sealed row are keyed tags, so someone
//! with the file and no key sees how many rows there are, their padded sizes,
//! which ones share a chat and day, and the order they were written in.

use std::path::Path;

use pigeon_core::MemberId;
use rusqlite::{params, Connection, OptionalExtension, Row};
use zeroize::Zeroizing;

use super::fact::{Conversation, FactId, HistoryFact, MessageRef};
use super::key::EntryKeys;
use super::seal::EntryName;
use super::state::State;
use super::store::MediaId;
use super::{HistoryError, HistoryOrigin};

pub(super) const DAY_MS: i64 = 86_400_000;
const SCHEMA_VERSION: u32 = 1;
/// `full_fsync` makes a commit survive a power cut on Apple devices, where a
/// plain `fsync` does not. The core forgets an event right after its commit.
const SETUP: &str = "
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = FULL;
    PRAGMA fullfsync = ON;
    PRAGMA checkpoint_fullfsync = ON;
    PRAGMA secure_delete = ON;";
const SCHEMA: &str = "
    BEGIN;
    CREATE TABLE entries (
        name BLOB NOT NULL PRIMARY KEY,
        day BLOB,
        about BLOB,
        outbox INTEGER NOT NULL,
        bytes BLOB NOT NULL
    );
    CREATE INDEX entries_day ON entries (day) WHERE day IS NOT NULL;
    CREATE INDEX entries_about ON entries (about) WHERE about IS NOT NULL;
    CREATE INDEX entries_outbox ON entries (outbox) WHERE outbox = 1;
    CREATE TABLE chats (tag BLOB NOT NULL PRIMARY KEY, bytes BLOB NOT NULL);
    CREATE TABLE removed (tag BLOB NOT NULL PRIMARY KEY) WITHOUT ROWID;
    CREATE TABLE removals (tag BLOB NOT NULL PRIMARY KEY, bytes BLOB NOT NULL);
    CREATE TABLE media (
        locator BLOB NOT NULL PRIMARY KEY,
        outbox INTEGER NOT NULL,
        bytes BLOB NOT NULL
    );
    CREATE TABLE sends (id INTEGER PRIMARY KEY, bytes BLOB NOT NULL);
    CREATE TABLE state (id INTEGER PRIMARY KEY CHECK (id = 0), bytes BLOB NOT NULL);
    PRAGMA user_version = 1;
    COMMIT;";

/// Added later, and unknown to a build that knows only the tables above.
const PENDING_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS pending (
        name BLOB NOT NULL PRIMARY KEY,
        about BLOB NOT NULL,
        bytes BLOB NOT NULL
    );
    CREATE INDEX IF NOT EXISTS pending_about ON pending (about);";

pub(super) fn open_database(path: &Path) -> Result<Connection, HistoryError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
    }
    let db = Connection::open(path)?;
    db.set_prepared_statement_cache_capacity(64);
    db.execute_batch(SETUP)?;
    match db.query_row("PRAGMA user_version", [], |row| row.get(0))? {
        0 => db.execute_batch(SCHEMA)?,
        SCHEMA_VERSION => {}
        _ => return Err(HistoryError::Newer),
    }
    db.execute_batch(PENDING_TABLE)?;
    Ok(db)
}

/// A fact on this device, where it came from, and whether the store still
/// needs it.
#[derive(Clone)]
pub(super) struct Held {
    pub(super) fact: HistoryFact,
    pub(super) origin: HistoryOrigin,
    pub(super) outbox: bool,
}

/// Something to delete from the store at the next sync.
pub(super) enum Removal {
    Fact(FactId),
    /// An entry whose key is gone, so only its name is known.
    Entry(EntryName),
    Media(MediaId),
}

/// Typed access to the rows, inside a transaction or outside one.
pub(super) struct Rows<'a> {
    pub(super) db: &'a Connection,
    pub(super) keys: &'a EntryKeys,
}

impl Rows<'_> {
    // MARK: - Entries

    pub(super) fn get(&self, id: FactId) -> Result<Option<Held>, HistoryError> {
        let row = self
            .db
            .prepare_cached("SELECT name, outbox, bytes FROM entries WHERE name = ?1")?
            .query_row([self.keys.name(id).0], sealed_row)
            .optional()?;
        Ok(row.and_then(|row| self.open(row)))
    }

    /// `None` for a row this device's key did not seal under that name. It is
    /// treated as missing: a damaged row must not stop messages from arriving.
    fn open(&self, (name, outbox, bytes): SealedRow) -> Option<Held> {
        let plaintext = self.keys.open(EntryName(name), &bytes)?;
        let (origin, fact) = split_origin(&plaintext)?;
        let fact = HistoryFact::decode(fact)?;
        (self.keys.name(fact.id()).0 == name).then_some(Held {
            fact,
            origin,
            outbox,
        })
    }

    pub(super) fn put(&self, held: &Held) -> Result<(), HistoryError> {
        let id = held.fact.id();
        let place = held.fact.place();
        let before = self.get(id)?.and_then(|held| held.fact.place());
        let mut plaintext = Zeroizing::new(origin_bytes(&held.origin));
        plaintext.extend_from_slice(&held.fact.encode());
        let entry = self.keys.seal(id, &plaintext)?;
        self.db
            .prepare_cached(
                "INSERT INTO entries (name, day, about, outbox, bytes) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (name) DO UPDATE
                 SET day = ?2, about = ?3, outbox = ?4, bytes = ?5",
            )?
            .execute(params![
                entry.name.0,
                place.map(|place| self.day_tag(&place.conversation, day_of(place.at_ms))),
                self.about_tag(&held.fact),
                held.outbox,
                entry.bytes,
            ])?;
        if let Some(place) = place {
            self.add_day(&place)?;
        }
        if let Some(before) = before.filter(|before| Some(*before) != place) {
            self.forget_empty_day(&before)?;
        }
        Ok(())
    }

    pub(super) fn delete(&self, fact: &HistoryFact) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM entries WHERE name = ?1")?
            .execute([self.keys.name(fact.id()).0])?;
        fact.place()
            .map_or(Ok(()), |place| self.forget_empty_day(&place))
    }

    /// Every edit, reaction, deletion, and kept attachment of a message.
    pub(super) fn changes_to(&self, message: FactId) -> Result<Vec<Held>, HistoryError> {
        let mut held = self.rows_about(self.change_tag(message))?;
        held.retain(|held| {
            held.fact
                .target()
                .is_some_and(|target| target.fact_id() == message)
        });
        Ok(held)
    }

    /// Messages in one group, or in any 1:1 chat, that carry this id. More
    /// than one only when a sender copied another's id.
    pub(super) fn messages_with_id(
        &self,
        group: Option<&[u8; 32]>,
        id: &str,
    ) -> Result<Vec<Held>, HistoryError> {
        let mut held = self.rows_about(self.message_tag(group, id))?;
        held.retain(|held| {
            matches!(&held.fact, HistoryFact::Message(message)
                if message.reference.group.as_ref() == group
                    && message.reference.id.eq_ignore_ascii_case(id))
        });
        Ok(held)
    }

    pub(super) fn contacts(&self) -> Result<Vec<Held>, HistoryError> {
        self.rows_about(self.contacts_tag())
    }

    fn contacts_tag(&self) -> [u8; 16] {
        self.keys.tag("contacts", &[])
    }

    fn rows_about(&self, tag: [u8; 16]) -> Result<Vec<Held>, HistoryError> {
        self.many(
            "SELECT name, outbox, bytes FROM entries WHERE about = ?1",
            [tag],
        )
    }

    /// The messages and deletion notices one chat shows on one day.
    pub(super) fn on_day(
        &self,
        conversation: &Conversation,
        day: i32,
    ) -> Result<Vec<Held>, HistoryError> {
        let mut held = self.many(
            "SELECT name, outbox, bytes FROM entries WHERE day = ?1",
            [self.day_tag(conversation, day)],
        )?;
        held.retain(|held| {
            held.fact.place().is_some_and(|place| {
                place.conversation == *conversation && day_of(place.at_ms) == day
            })
        });
        Ok(held)
    }

    /// Up to `limit` entries the store needs, oldest first.
    pub(super) fn outbox(&self, limit: usize) -> Result<Vec<Held>, HistoryError> {
        self.many(
            "SELECT name, outbox, bytes FROM entries WHERE outbox = 1 ORDER BY rowid LIMIT ?1",
            [limit as i64],
        )
    }

    /// Up to `limit` rows after `row`, in the order they were written. `None`
    /// stands for one that does not open.
    pub(super) fn written_after(
        &self,
        row: i64,
        limit: usize,
    ) -> Result<Vec<(i64, Option<Held>)>, HistoryError> {
        let mut statement = self.db.prepare_cached(
            "SELECT rowid, name, outbox, bytes FROM entries WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
        )?;
        let rows = statement.query_map(params![row, limit as i64], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?, row.get(3)?)))
        })?;
        rows.map(|row| {
            let (at, sealed): (i64, SealedRow) = row?;
            Ok((at, self.open(sealed)))
        })
        .collect()
    }

    fn many(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<Held>, HistoryError> {
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map(params, sealed_row)?;
        let mut held = Vec::new();
        for row in rows {
            held.extend(self.open(row?));
        }
        Ok(held)
    }

    /// Hands every fact to `visit`, a row at a time.
    pub(super) fn each(&self, mut visit: impl FnMut(Held)) -> Result<(), HistoryError> {
        let mut statement = self.db.prepare("SELECT name, outbox, bytes FROM entries")?;
        for row in statement.query_map([], sealed_row)? {
            if let Some(held) = self.open(row?) {
                visit(held);
            }
        }
        Ok(())
    }

    /// Unless the fact changed while it was on its way to the store.
    pub(super) fn sent_to_store(&self, sent: &HistoryFact) -> Result<(), HistoryError> {
        let id = sent.id();
        if self.get(id)?.is_none_or(|held| held.fact != *sent) {
            return Ok(());
        }
        self.db
            .prepare_cached("UPDATE entries SET outbox = 0 WHERE name = ?1")?
            .execute([self.keys.name(id).0])?;
        Ok(())
    }

    pub(super) fn send_all_again(&self) -> Result<(), HistoryError> {
        self.db.execute("UPDATE entries SET outbox = 1", [])?;
        self.db.execute("UPDATE media SET outbox = 1", [])?;
        Ok(())
    }

    // MARK: - Tags

    pub(super) fn day_tag(&self, conversation: &Conversation, day: i32) -> [u8; 16] {
        self.keys
            .tag("day", &[&conversation.to_bytes(), &day.to_be_bytes()])
    }

    fn change_tag(&self, message: FactId) -> [u8; 16] {
        self.keys.tag("change", &[&message.0])
    }

    fn message_tag(&self, group: Option<&[u8; 32]>, id: &str) -> [u8; 16] {
        let group = group.map_or(&[][..], |group| group.as_slice());
        self.keys
            .tag("id", &[group, id.to_ascii_uppercase().as_bytes()])
    }

    fn about_tag(&self, fact: &HistoryFact) -> Option<[u8; 16]> {
        match fact {
            HistoryFact::Message(message) => {
                let MessageRef { group, id, .. } = &message.reference;
                Some(self.message_tag(group.as_ref(), id))
            }
            HistoryFact::Contact(_) => Some(self.contacts_tag()),
            fact => fact
                .target()
                .map(|target| self.change_tag(target.fact_id())),
        }
    }

    // MARK: - Deletions

    pub(super) fn is_removed(&self, message: FactId) -> Result<bool, HistoryError> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM removed WHERE tag = ?1")?
            .exists([self.keys.tag("removed", &[&message.0])])?)
    }

    /// Whether the message was not removed before.
    pub(super) fn remove(&self, message: FactId) -> Result<bool, HistoryError> {
        Ok(self
            .db
            .prepare_cached("INSERT OR IGNORE INTO removed (tag) VALUES (?1)")?
            .execute([self.keys.tag("removed", &[&message.0])])?
            > 0)
    }

    pub(super) fn queue_removal(&self, removal: &Removal) -> Result<(), HistoryError> {
        let bytes = removal.to_bytes();
        self.db
            .prepare_cached("INSERT OR IGNORE INTO removals (tag, bytes) VALUES (?1, ?2)")?
            .execute(params![
                self.keys.tag("removal", &[&bytes]),
                self.keys.seal_local("removal", &bytes)?,
            ])?;
        Ok(())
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

    // MARK: - State

    pub(super) fn state(&self) -> Result<State, HistoryError> {
        let sealed: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT bytes FROM state")?
            .query_row([], |row| row.get(0))
            .optional()?;
        match sealed {
            None => Ok(State::default()),
            Some(sealed) => self
                .keys
                .open_local("state", &sealed)
                .and_then(|bytes| State::decode(&bytes))
                .ok_or(HistoryError::Corrupt(
                    "it does not open under this vault's key",
                )),
        }
    }

    pub(super) fn put_state(&self, state: &State) -> Result<(), HistoryError> {
        let sealed = self
            .keys
            .seal_local("state", &Zeroizing::new(state.encode()))?;
        self.db
            .prepare_cached("INSERT OR REPLACE INTO state (id, bytes) VALUES (0, ?1)")?
            .execute([sealed])?;
        Ok(())
    }
}

/// The message a fact is, or changes.
pub(super) fn message_of(held: &Held) -> FactId {
    held.fact
        .target()
        .map_or_else(|| held.fact.id(), MessageRef::fact_id)
}

type SealedRow = ([u8; 16], bool, Vec<u8>);

fn sealed_row(row: &Row<'_>) -> rusqlite::Result<SealedRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

pub(super) fn day_of(at_ms: i64) -> i32 {
    at_ms.div_euclid(DAY_MS) as i32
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

fn origin_bytes(origin: &HistoryOrigin) -> Vec<u8> {
    match origin {
        HistoryOrigin::ThisDevice => vec![0],
        HistoryOrigin::Store => vec![1],
        HistoryOrigin::Device(member) => [&[2], member.as_bytes().as_slice()].concat(),
    }
}

fn split_origin(plaintext: &[u8]) -> Option<(HistoryOrigin, &[u8])> {
    let (tag, rest) = plaintext.split_first()?;
    match tag {
        0 => Some((HistoryOrigin::ThisDevice, rest)),
        1 => Some((HistoryOrigin::Store, rest)),
        2 => {
            let (member, fact) = rest.split_at_checked(48)?;
            let member = MemberId::from_bytes(member).ok()?;
            Some((HistoryOrigin::Device(member), fact))
        }
        _ => None,
    }
}

/// Leaves out what only another device vouches for, unless nothing else is here.
pub(super) fn better_sourced(mut held: Vec<Held>) -> Vec<Held> {
    if !held.iter().all(|held| held.origin.is_word()) {
        held.retain(|held| !held.origin.is_word());
    }
    held
}
