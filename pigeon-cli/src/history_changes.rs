// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Edits, deletes for everyone, and read receipts in history (ADR 0014).
//! Each received change is looked up only in the chat of its authenticated
//! sender and checked with `change::check`, so a member can change only the
//! messages they sent, inside the window, by this device's clock.

use pigeon_client::change::{self, MessageChange, MessageChangeRefusal, Original};

use super::{Delivery, History, HistoryEntry};
use crate::Result;

/// Why this user cannot change their own message, in words.
pub fn refusal_text(refusal: MessageChangeRefusal, change: MessageChange) -> &'static str {
    match (refusal, change) {
        (MessageChangeRefusal::WindowClosed, MessageChange::Edit { .. }) => {
            "a message can be edited for 15 minutes after it was sent"
        }
        (MessageChangeRefusal::WindowClosed, MessageChange::Delete) => {
            "a message can be deleted for everyone for 24 hours after it was sent"
        }
        (MessageChangeRefusal::AlreadyDeleted, _) => "that message was deleted",
        (MessageChangeRefusal::EmptyText, _) => "the new text is empty",
        (MessageChangeRefusal::NotOriginalSender, _) => "only its sender can change a message",
    }
}

fn check(
    change: MessageChange,
    entry: &HistoryEntry,
    sender: &str,
    changer: &str,
    now_ms: i64,
) -> std::result::Result<(), MessageChangeRefusal> {
    change::check(
        change,
        Original {
            sender,
            recorded_at_ms: entry.at_ms,
            deleted: entry.deleted,
            has_attachments: !entry.attachments.is_empty(),
        },
        changer,
        now_ms,
    )
}

fn edit(entry: &mut HistoryEntry, text: &str) {
    let earlier = std::mem::replace(&mut entry.text, text.to_owned());
    entry.edits.push(earlier);
    if entry.edits.len() > change::MAX_KEPT_EDIT_VERSIONS {
        entry.edits.remove(0);
    }
}

fn delete(entry: &mut HistoryEntry) {
    entry.deleted = true;
    entry.text.clear();
    entry.edits.clear();
    entry.attachments.clear();
}

impl History {
    fn received_mut(&mut self, chat: &str, message_id: &str) -> Option<&mut HistoryEntry> {
        self.sealed
            .history
            .get_mut(chat)?
            .iter_mut()
            .find(|entry| !entry.mine && !entry.system && entry.id == message_id)
    }

    /// Applies `from`'s edit of a message they sent in their chat. Returns
    /// whether history changed; a refused or repeated edit changes nothing.
    pub(super) fn apply_edit(
        &mut self,
        from: &str,
        message_id: &str,
        text: &str,
        now: i64,
    ) -> bool {
        let Some(entry) = self.received_mut(from, message_id) else {
            return false;
        };
        let change = MessageChange::Edit {
            empty_text: text.is_empty(),
        };
        if entry.text == text || check(change, entry, from, from, now).is_err() {
            return false;
        }
        edit(entry, text);
        true
    }

    pub(super) fn apply_delete(&mut self, from: &str, message_id: &str, now: i64) -> bool {
        let Some(entry) = self.received_mut(from, message_id) else {
            return false;
        };
        if check(MessageChange::Delete, entry, from, from, now).is_err() {
            return false;
        }
        delete(entry);
        true
    }

    /// Marks this user's messages to `by` read, unless read receipts are off
    /// in that chat.
    pub(super) fn mark_read(&mut self, by: &str, message_ids: &[String]) -> bool {
        if !self.receipts_on(by) {
            return false;
        }
        let Some(history) = self.sealed.history.get_mut(by) else {
            return false;
        };
        let mut changed = false;
        for entry in history
            .iter_mut()
            .filter(|entry| entry.mine && !entry.system && message_ids.contains(&entry.id))
        {
            if entry.delivery != Some(Delivery::Read) {
                entry.delivery = Some(Delivery::Read);
                changed = true;
            }
        }
        changed
    }

    pub fn receipts_on(&self, chat: &str) -> bool {
        !self.sealed.receipts_off.contains(chat)
    }

    pub fn set_receipts(&mut self, chat: &str, on: bool) -> Result<()> {
        if on {
            self.sealed.receipts_off.remove(chat);
        } else {
            self.sealed.receipts_off.insert(chat.to_owned());
        }
        self.save()
    }

    /// Received messages in `chat` not displayed before, now marked seen and
    /// sealed. The caller sends a read receipt for them when receipts are on.
    pub fn take_unseen(&mut self, chat: &str) -> Result<Vec<String>> {
        let Some(history) = self.sealed.history.get_mut(chat) else {
            return Ok(Vec::new());
        };
        let ids: Vec<String> = history
            .iter_mut()
            .filter(|entry| !entry.mine && !entry.system && !entry.deleted && !entry.seen)
            .map(|entry| {
                entry.seen = true;
                entry.id.clone()
            })
            .collect();
        if !ids.is_empty() {
            self.save()?;
        }
        Ok(ids)
    }

    /// This user's newest message in `chat` that is not deleted.
    pub fn last_own(&self, chat: &str) -> Option<&HistoryEntry> {
        self.of(chat)
            .iter()
            .rev()
            .find(|entry| entry.mine && !entry.system && !entry.deleted)
    }

    /// Whether this user, `me`, may make `change` to their message `entry`.
    pub fn may_change(
        entry: &HistoryEntry,
        me: &str,
        change: MessageChange,
        now: i64,
    ) -> std::result::Result<(), &'static str> {
        check(change, entry, me, me, now).map_err(|refusal| refusal_text(refusal, change))
    }

    /// Records an edit or delete this user sent of their message `id`.
    pub fn change_own(&mut self, chat: &str, id: &str, new_text: Option<&str>) -> Result<()> {
        let entry = self
            .sealed
            .history
            .get_mut(chat)
            .and_then(|history| {
                history
                    .iter_mut()
                    .find(|entry| entry.mine && entry.id == id)
            })
            .ok_or("that message is no longer in history")?;
        match new_text {
            Some(text) => edit(entry, text),
            None => delete(entry),
        }
        self.save()
    }
}

#[cfg(test)]
#[path = "history_changes_tests.rs"]
mod tests;
