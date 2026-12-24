// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The history on this device: opening it, writing to it, and deleting from
//! it. Each change is one durable transaction, so a crash leaves all of it or
//! none of it, and doing it again changes nothing more.

use std::path::Path;

use pigeon_core::MemberId;
use rusqlite::{Connection, params};
use zeroize::Zeroizing;

use super::fact::{ContactFact, Conversation, FactId, HistoryFact, MessageRef};
use super::join::recorded_at;
use super::key::{EntryKeys, HistoryKey, random_id};
use super::merge::Merge;
use super::people::{People, is_ephemeral};
use super::rows::{Rows, message_of, open_database};
use super::state::State;
use super::{HistoryError, HistoryOrigin};
use crate::vault::{HISTORY_DATABASE, Vault};

/// Message history on this device, open. A host reads it through
/// [`Client::history`](crate::client::Client::history). The client writes
/// what is sent and received; a host only deletes, marks what was read, keeps
/// attachments, files notes, and imports what it kept itself before.
pub struct History {
    pub(super) db: Connection,
    pub(super) keys: EntryKeys,
    /// The last time a fact was recorded, so two never share one and a chat
    /// keeps its order when the clock steps back.
    last_ms: i64,
}

/// A command noted before the core ran it, whose outcome history does not hold.
pub(crate) struct UnfinishedSend {
    pub(crate) id: i64,
    pub(crate) command: Zeroizing<Vec<u8>>,
}

impl History {
    pub(crate) fn open(vault: &Vault) -> Result<Self, HistoryError> {
        let secret = vault
            .history_key()
            .map_err(|error| HistoryError::Storage(error.to_string()))?;
        Self::open_at(&vault.dir().join(HISTORY_DATABASE), &secret)
    }

    pub(super) fn open_at(path: &Path, secret: &[u8; 32]) -> Result<Self, HistoryError> {
        let history = Self {
            db: open_database(path)?,
            keys: EntryKeys::local(secret),
            last_ms: 0,
        };
        history.note_version()?;
        Ok(history)
    }

    pub(super) fn rows(&self) -> Rows<'_> {
        Rows {
            db: &self.db,
            keys: &self.keys,
        }
    }

    /// Runs `change` in one transaction, and saves the state with it.
    pub(super) fn change<T>(
        &self,
        change: impl FnOnce(&mut Merge<'_>) -> Result<T, HistoryError>,
    ) -> Result<T, HistoryError> {
        let transaction = self.db.unchecked_transaction()?;
        let rows = Rows {
            db: &transaction,
            keys: &self.keys,
        };
        let mut state = rows.state()?;
        let before = state.encode();
        let mut merge = Merge {
            rows,
            state: &mut state,
        };
        let result = change(&mut merge)?;
        let after = state.encode();
        if after != before {
            Rows {
                db: &transaction,
                keys: &self.keys,
            }
            .put_state(&state)?;
        }
        transaction.commit()?;
        Ok(result)
    }

    /// `now_ms`, or just after the last fact if the clock has not moved on.
    pub(super) fn tick(&mut self, now_ms: i64) -> i64 {
        self.last_ms = now_ms.max(self.last_ms + 1);
        self.last_ms
    }

    pub(super) fn state(&self) -> Result<State, HistoryError> {
        self.rows().state()
    }

    /// Deletes a message from this person's history on every device. The
    /// other side of the chat keeps it. It also removes a "This message was
    /// deleted" notice.
    pub fn delete_for_me(&mut self, message: &MessageRef) -> Result<(), HistoryError> {
        self.change(|merge| merge.remove_messages([message.fact_id()]))?;
        self.scrub()
    }

    /// Deletes every message the chat shows on this device, on all of this
    /// person's devices. A message that has not reached this device stays.
    pub fn clear(&mut self, conversation: &Conversation) -> Result<(), HistoryError> {
        self.change(|merge| {
            let mut messages: Vec<FactId> = Vec::new();
            let people = People::load(&merge.rows)?;
            merge
                .rows
                .delete_notes_in(&people.with_name(conversation))?;
            for chat in people.filed_under(conversation) {
                for day in merge.rows.days(&chat)? {
                    for held in merge.rows.on_day(&chat, day)? {
                        messages.push(message_of(&held));
                    }
                }
            }
            merge.remove_messages(messages)
        })?;
        self.scrub()
    }

    /// Deletes all history on every device. The next sync empties the store
    /// and replaces the history key, so a copy someone kept of the store
    /// stays closed. What is left is a list of random-looking ids that stops
    /// a device that was offline from bringing messages back.
    pub fn delete_all(&mut self, now_ms: i64) -> Result<(), HistoryError> {
        self.change(|merge| {
            let state = &mut merge.state;
            let id = if state.store_used {
                let key = HistoryKey::newer_than(state.newest_key_ms(), now_ms)?;
                let id = key.id().0;
                state.wipe = Some(key);
                id
            } else {
                random_id()?
            };
            merge.rows.delete_all_notes()?;
            let dead_keys = state.known_keys.iter().map(|(id, _)| *id).collect();
            merge.apply(
                HistoryFact::HistoryDeleted {
                    id,
                    at_ms: now_ms,
                    dead_keys,
                },
                HistoryOrigin::ThisDevice,
            )
        })?;
        self.scrub()
    }

    /// Clears what a deletion left in the write-ahead log. SQLite already
    /// overwrote it in the database.
    fn scrub(&self) -> Result<(), HistoryError> {
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    /// Records that this person has read these messages, and all before them,
    /// for their other devices. It sends nothing to anyone else. The client
    /// does it for what a host passes to `mark_read` and `mark_group_read`.
    pub fn mark_read(
        &mut self,
        messages: impl IntoIterator<Item = MessageRef>,
    ) -> Result<(), HistoryError> {
        self.change(|merge| {
            for message in messages {
                let Some(place) = merge
                    .rows
                    .get(message.fact_id())?
                    .and_then(|held| held.fact.place())
                else {
                    continue;
                };
                merge.apply(
                    HistoryFact::ReadUpTo {
                        conversation: place.conversation,
                        at_ms: place.at_ms,
                    },
                    HistoryOrigin::ThisDevice,
                )?;
            }
            Ok(())
        })
    }

    /// Writes down who this device's contacts are, for a device that has only
    /// the history. Only what changed since the last call is written, a block
    /// that `writer`, this device, lifted since then included.
    pub(crate) fn record_contacts(
        &mut self,
        writer: &MemberId,
        mut contacts: Vec<ContactFact>,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        let now_ms = self.tick(now_ms);
        self.change(|merge| {
            for held in merge.rows.contacts()? {
                let HistoryFact::Contact(held) = held.fact else {
                    continue;
                };
                let is_lifted = held.blocked
                    && held.writer == *writer
                    && !contacts.iter().any(|contact| contact.person == held.person);
                if is_lifted {
                    contacts.push(ContactFact {
                        blocked: false,
                        ..held
                    });
                }
            }
            for mut contact in contacts {
                let id = FactId::contact(&contact.person, &contact.writer);
                if let Some(held) = merge.rows.get(id)? {
                    let written_ms = recorded_at(&held.fact);
                    contact.updated_at_ms = written_ms;
                    if held.fact == HistoryFact::Contact(contact.clone()) {
                        continue;
                    }
                    contact.updated_at_ms = now_ms.max(written_ms + 1);
                } else {
                    contact.updated_at_ms = now_ms;
                }
                merge.apply(HistoryFact::Contact(contact), HistoryOrigin::ThisDevice)?;
            }
            Ok(())
        })
    }

    /// Notes a command that sends something, before the core runs it.
    pub(crate) fn begin_send(&self, command: &[u8]) -> Result<i64, HistoryError> {
        let sealed = self.keys.seal_local("send", command)?;
        self.db
            .prepare_cached("INSERT INTO sends (bytes) VALUES (?1)")?
            .execute(params![sealed])?;
        Ok(self.db.last_insert_rowid())
    }

    /// Forgets a command the core refused.
    pub(crate) fn cancel_send(&self, send: i64) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM sends WHERE id = ?1")?
            .execute([send])?;
        Ok(())
    }

    /// Commands whose outcome history does not hold, oldest first.
    pub(crate) fn unfinished_sends(&self) -> Result<Vec<UnfinishedSend>, HistoryError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT id, bytes FROM sends ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut sends = Vec::new();
        for row in rows {
            let (id, sealed) = row?;
            let command = self
                .keys
                .open_local("send", &sealed)
                .ok_or(HistoryError::Corrupt("a send in progress"))?;
            sends.push(UnfinishedSend { id, command });
        }
        Ok(sends)
    }

    /// Whether the chat is ephemeral, so history records none of it.
    pub fn is_ephemeral(&self, conversation: &Conversation) -> Result<bool, HistoryError> {
        is_ephemeral(&self.rows(), &self.state()?, conversation)
    }
}
