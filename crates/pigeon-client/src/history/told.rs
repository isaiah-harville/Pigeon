// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Live changes to messages that this device knows only from another of the
//! person's devices. Each waits here, sealed, with who made it. A better source
//! that brings the message settles it, by the rules every host follows and by
//! that source's date. Until then it shows on the told copy, if it was in time
//! by the date that was told. So nothing that was told decides which message a
//! change reaches in the person's store, or lets a late one through.

use pigeon_core::{MemberId, MessageChange};
use prost::Message;
use rusqlite::params;

use super::fact::{Conversation, FactId, HistoryFact, MessageFact};
use super::merge::{recorded_at, Merge};
use super::people::is_same_chat;
use super::record::{verdict, Author};
use super::rows::{Held, Rows};
use super::{HistoryError, HistoryOrigin};

pub(super) struct Pending {
    pub(super) change: HistoryFact,
    pub(super) by: Author,
    pub(super) conversation: Conversation,
    /// Whether the told copy shows it, or is gone because of it.
    pub(super) is_shown: bool,
}

#[derive(Clone, PartialEq, Message)]
struct WirePending {
    #[prost(bytes = "vec", tag = "1")]
    change: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    device: Vec<u8>,
    #[prost(bool, tag = "3")]
    is_me: bool,
    /// Written as the 1:1 chat with that person.
    #[prost(bytes = "vec", optional, tag = "4")]
    group_person: Option<Vec<u8>>,
    #[prost(bytes = "vec", tag = "5")]
    conversation: Vec<u8>,
    #[prost(bool, tag = "6")]
    is_shown: bool,
}

impl Pending {
    fn encode(&self) -> Vec<u8> {
        let person = self.by.group_person;
        WirePending {
            change: self.change.encode().to_vec(),
            device: self.by.device.as_bytes().to_vec(),
            is_me: self.by.is_me,
            group_person: person.map(|person| Conversation::Direct(person).to_bytes()),
            conversation: self.conversation.to_bytes(),
            is_shown: self.is_shown,
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let wire = WirePending::decode(bytes).ok()?;
        let group_person = match wire.group_person {
            Some(bytes) => match Conversation::from_bytes(&bytes)? {
                Conversation::Direct(person) => Some(person),
                Conversation::Group(_) => return None,
            },
            None => None,
        };
        Some(Self {
            change: HistoryFact::decode(&wire.change)?,
            by: Author {
                device: MemberId::from_bytes(&wire.device).ok()?,
                is_me: wire.is_me,
                group_person,
            },
            conversation: Conversation::from_bytes(&wire.conversation)?,
            is_shown: wire.is_shown,
        })
    }

    /// Whether the change may be made to `message`, which a better source has.
    fn may_change(&self, rows: &Rows<'_>, message: &MessageFact) -> Result<bool, HistoryError> {
        if !is_same_chat(rows, &message.conversation, &self.conversation)? {
            return Ok(false);
        }
        let message = MessageFact {
            conversation: self.conversation,
            ..message.clone()
        };
        let change = match &self.change {
            HistoryFact::Edit(edit) => MessageChange::Edit {
                empty_text: edit.text.is_empty(),
            },
            HistoryFact::Deletion(_) => MessageChange::Delete,
            _ => return Ok(true),
        };
        let at_ms = recorded_at(&self.change);
        let verdict = verdict(&[message], &self.conversation, &self.by, change, at_ms);
        Ok(verdict == Some(Ok(())))
    }
}

impl Rows<'_> {
    fn pending_tag(&self, message: FactId) -> [u8; 16] {
        self.keys.tag("pending", &[&message.0])
    }

    /// Changes that wait for `message`, in the order they arrived.
    pub(super) fn pending(&self, message: FactId) -> Result<Vec<Pending>, HistoryError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT bytes FROM pending WHERE about = ?1 ORDER BY rowid")?;
        let rows = statement.query_map([self.pending_tag(message)], |row| row.get(0))?;
        let mut pending = Vec::new();
        for row in rows {
            let sealed: Vec<u8> = row?;
            let bytes = self.keys.open_local("pending", &sealed);
            pending.extend(bytes.and_then(|bytes| Pending::decode(&bytes)));
        }
        Ok(pending)
    }

    pub(super) fn forget_pending(&self, message: FactId) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM pending WHERE about = ?1")?
            .execute([self.pending_tag(message)])?;
        Ok(())
    }

    /// Forgets changes that arrived by `at_ms`, or all of them for `None`.
    pub(super) fn forget_pending_until(&self, at_ms: Option<i64>) -> Result<(), HistoryError> {
        let mut statement = self.db.prepare("SELECT name, bytes FROM pending")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut old = Vec::new();
        for row in rows {
            let (name, sealed): (Vec<u8>, Vec<u8>) = row?;
            let bytes = self.keys.open_local("pending", &sealed);
            let pending = bytes.and_then(|bytes| Pending::decode(&bytes));
            if pending.is_none_or(|pending| {
                at_ms.is_none_or(|at_ms| recorded_at(&pending.change) <= at_ms)
            }) {
                old.push(name);
            }
        }
        for name in old {
            self.db
                .prepare_cached("DELETE FROM pending WHERE name = ?1")?
                .execute([name])?;
        }
        Ok(())
    }
}

impl Merge<'_> {
    /// Keeps a live change until a better source has its message, and makes it
    /// to the told copy if that shows it.
    pub(super) fn keep_pending(&mut self, pending: Pending) -> Result<(), HistoryError> {
        let Some(message) = pending.change.target().map(|target| target.fact_id()) else {
            return Ok(());
        };
        let sealed = self.rows.keys.seal_local("pending", &pending.encode())?;
        let name = self
            .rows
            .keys
            .tag("pending change", &[&pending.change.id().0]);
        self.rows
            .db
            .prepare_cached(
                "INSERT OR IGNORE INTO pending (name, about, bytes) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![name, self.rows.pending_tag(message), sealed])?;
        if !pending.is_shown {
            return Ok(());
        }
        if matches!(pending.change, HistoryFact::Deletion(_)) {
            return self.forget_told(message);
        }
        self.rows.put(&Held {
            fact: pending.change,
            origin: HistoryOrigin::Device(pending.by.device),
            outbox: false,
        })
    }

    /// Makes the changes that waited for `message`, now that a better source
    /// has it.
    pub(super) fn settle_pending(&mut self, message: &MessageFact) -> Result<(), HistoryError> {
        let id = message.reference.fact_id();
        let waiting = self.rows.pending(id)?;
        if waiting.is_empty() {
            return Ok(());
        }
        self.rows.forget_pending(id)?;
        for pending in waiting {
            if pending.may_change(&self.rows, message)? {
                self.apply(pending.change, HistoryOrigin::ThisDevice)?;
            }
        }
        Ok(())
    }

    /// Whether a told copy of `message` was changed live. Then what a device
    /// tells about the message does not delete it.
    pub(super) fn has_live_change(&self, message: FactId) -> Result<bool, HistoryError> {
        let pending = self.rows.pending(message)?;
        Ok(pending.iter().any(|pending| pending.is_shown))
    }

    /// Whether the sender deleted a told copy of `message` live, so no device
    /// may tell of it again.
    pub(super) fn is_told_deleted(&self, message: FactId) -> Result<bool, HistoryError> {
        let mut pending = self.rows.pending(message)?.into_iter();
        Ok(pending
            .any(|pending| pending.is_shown && matches!(pending.change, HistoryFact::Deletion(_))))
    }

    /// Drops a told message with every change to it.
    pub(super) fn forget_told(&mut self, message: FactId) -> Result<(), HistoryError> {
        let changes = self.rows.changes_to(message)?.into_iter();
        for held in changes.chain(self.rows.get(message)?) {
            self.rows.delete(&held.fact)?;
        }
        Ok(())
    }

    /// Drops all that shows on a told message, now that a better source has it.
    pub(super) fn drop_told_changes(&mut self, message: FactId) -> Result<(), HistoryError> {
        for held in self.rows.changes_to(message)? {
            if held.origin.is_word() {
                self.rows.delete(&held.fact)?;
            }
        }
        Ok(())
    }
}
