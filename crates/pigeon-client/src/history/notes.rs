// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host files beside a chat: delivery marks, a message it has not sent
//! yet, a line of its own. History seals notes in the same database and reads
//! none of them. They stay on this device.

use std::collections::BTreeSet;

use rusqlite::params;
use zeroize::Zeroizing;

use super::fact::Conversation;
use super::people::People;
use super::rows::Rows;
use super::{History, HistoryError};

/// Added after the first schema, and unknown to a build from before.
pub(super) const NOTES_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS notes (
        tag BLOB NOT NULL PRIMARY KEY,
        chat BLOB NOT NULL,
        bytes BLOB NOT NULL
    );
    CREATE INDEX IF NOT EXISTS notes_chat ON notes (chat);";

const LENGTH_BYTES: usize = 4;

/// Bytes a host files under a chat and an id of its choice. It holds
/// plaintext and implements no serialization trait: keep it in memory.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryNote {
    pub conversation: Conversation,
    pub id: String,
    pub bytes: Vec<u8>,
}

/// Prints no content.
impl std::fmt::Debug for HistoryNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HistoryNote(..)")
    }
}

impl HistoryNote {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(Vec::new());
        for part in [&self.conversation.to_bytes(), self.id.as_bytes()] {
            bytes.extend_from_slice(&(part.len() as u32).to_be_bytes());
            bytes.extend_from_slice(part);
        }
        bytes.extend_from_slice(&self.bytes);
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (conversation, rest) = split_part(bytes)?;
        let (id, bytes) = split_part(rest)?;
        Some(Self {
            conversation: Conversation::from_bytes(conversation)?,
            id: String::from_utf8(id.to_vec()).ok()?,
            bytes: bytes.to_vec(),
        })
    }
}

fn split_part(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<LENGTH_BYTES>()?;
    rest.split_at_checked(u32::from_be_bytes(*length) as usize)
}

impl History {
    /// Every note, in the order first written.
    pub fn notes(&self) -> Result<Vec<HistoryNote>, HistoryError> {
        self.rows().notes()
    }

    /// Writes `put` over any note with the same chat and id and deletes
    /// `deleted`, all or nothing. [`History::clear`] deletes the chat's notes
    /// and [`History::delete_all`] deletes every note. Deleting one message
    /// leaves its note to the host.
    pub fn change_notes(
        &mut self,
        put: &[HistoryNote],
        deleted: &[(Conversation, String)],
    ) -> Result<(), HistoryError> {
        self.change(|merge| {
            for (conversation, id) in deleted {
                merge.rows.delete_note(conversation, id)?;
            }
            put.iter().try_for_each(|note| merge.rows.put_note(note))
        })
    }
}

impl Rows<'_> {
    /// A damaged note counts as missing, like a damaged entry.
    pub(super) fn notes(&self) -> Result<Vec<HistoryNote>, HistoryError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT tag, bytes FROM notes ORDER BY rowid")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, [u8; 16]>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut notes = Vec::new();
        for row in rows {
            let (tag, sealed) = row?;
            notes.extend(
                self.keys
                    .open_local("note", &sealed)
                    .and_then(|bytes| HistoryNote::decode(&bytes))
                    .filter(|note| self.note_tag(&note.conversation, &note.id) == tag),
            );
        }
        Ok(notes)
    }

    pub(super) fn put_note(&self, note: &HistoryNote) -> Result<(), HistoryError> {
        self.db
            .prepare_cached(
                "INSERT INTO notes (tag, chat, bytes) VALUES (?1, ?2, ?3)
                 ON CONFLICT (tag) DO UPDATE SET bytes = ?3",
            )?
            .execute(params![
                self.note_tag(&note.conversation, &note.id),
                self.notes_tag(&note.conversation),
                self.keys.seal_local("note", &note.encode())?,
            ])?;
        Ok(())
    }

    fn delete_note(&self, conversation: &Conversation, id: &str) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM notes WHERE tag = ?1")?
            .execute([self.note_tag(conversation, id)])?;
        Ok(())
    }

    pub(super) fn delete_notes_in(
        &self,
        chats: &BTreeSet<Conversation>,
    ) -> Result<(), HistoryError> {
        for chat in chats {
            self.db
                .prepare_cached("DELETE FROM notes WHERE chat = ?1")?
                .execute([self.notes_tag(chat)])?;
        }
        Ok(())
    }

    pub(super) fn delete_all_notes(&self) -> Result<(), HistoryError> {
        self.db.execute("DELETE FROM notes", [])?;
        Ok(())
    }

    fn note_tag(&self, conversation: &Conversation, id: &str) -> [u8; 16] {
        self.keys
            .tag("note", &[&conversation.to_bytes(), id.as_bytes()])
    }

    fn notes_tag(&self, conversation: &Conversation) -> [u8; 16] {
        self.keys.tag("notes", &[&conversation.to_bytes()])
    }
}

impl People {
    /// The chat of a note, and every other name of it.
    pub(super) fn with_name(&self, chat: &Conversation) -> BTreeSet<Conversation> {
        let mut names = self.filed_under(chat);
        names.insert(*chat);
        names
    }
}
