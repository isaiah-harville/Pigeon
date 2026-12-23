// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which days each chat has something to show on, so the newest messages of a
//! long chat are found without opening the rest.

use prost::Message;
use rusqlite::{OptionalExtension, params};

use super::HistoryError;
use super::fact::{Conversation, Place};
use super::rows::{Rows, day_of};

#[derive(Clone, PartialEq, Message)]
struct ChatDays {
    #[prost(bytes = "vec", tag = "1")]
    conversation: Vec<u8>,
    /// Days since 1970 on which the chat has something to show, ascending.
    #[prost(sint32, repeated, tag = "2")]
    days: Vec<i32>,
}

impl Rows<'_> {
    pub(super) fn chats(&self) -> Result<Vec<(Conversation, Vec<i32>)>, HistoryError> {
        let mut statement = self.db.prepare_cached("SELECT bytes FROM chats")?;
        let rows = statement.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
        let mut chats = Vec::new();
        for row in rows {
            chats.extend(self.open_chat(&row?));
        }
        Ok(chats)
    }

    pub(super) fn days(&self, conversation: &Conversation) -> Result<Vec<i32>, HistoryError> {
        let row: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT bytes FROM chats WHERE tag = ?1")?
            .query_row([self.chat_tag(conversation)], |row| row.get(0))
            .optional()?;
        Ok(row
            .and_then(|bytes| self.open_chat(&bytes))
            .filter(|(chat, _)| chat == conversation)
            .map(|(_, days)| days)
            .unwrap_or_default())
    }

    fn open_chat(&self, sealed: &[u8]) -> Option<(Conversation, Vec<i32>)> {
        let chat = ChatDays::decode(self.keys.open_local("chat", sealed)?.as_slice()).ok()?;
        Some((Conversation::from_bytes(&chat.conversation)?, chat.days))
    }

    fn chat_tag(&self, conversation: &Conversation) -> [u8; 16] {
        self.keys.tag("chat", &[&conversation.to_bytes()])
    }

    pub(super) fn add_day(&self, place: &Place) -> Result<(), HistoryError> {
        let mut days = self.days(&place.conversation)?;
        if let Err(at) = days.binary_search(&day_of(place.at_ms)) {
            days.insert(at, day_of(place.at_ms));
            self.put_days(&place.conversation, days)?;
        }
        Ok(())
    }

    pub(super) fn forget_empty_day(&self, place: &Place) -> Result<(), HistoryError> {
        let day = day_of(place.at_ms);
        let used = self
            .db
            .prepare_cached("SELECT 1 FROM entries WHERE day = ?1 LIMIT 1")?
            .exists([self.day_tag(&place.conversation, day)])?;
        if used {
            return Ok(());
        }
        let mut days = self.days(&place.conversation)?;
        days.retain(|known| *known != day);
        self.put_days(&place.conversation, days)
    }

    fn put_days(&self, conversation: &Conversation, days: Vec<i32>) -> Result<(), HistoryError> {
        let tag = self.chat_tag(conversation);
        if days.is_empty() {
            self.db
                .prepare_cached("DELETE FROM chats WHERE tag = ?1")?
                .execute([tag])?;
            return Ok(());
        }
        let chat = ChatDays {
            conversation: conversation.to_bytes(),
            days,
        };
        let sealed = self.keys.seal_local("chat", &chat.encode_to_vec())?;
        self.db
            .prepare_cached("INSERT OR REPLACE INTO chats (tag, bytes) VALUES (?1, ?2)")?
            .execute(params![tag, sealed])?;
        Ok(())
    }
}
