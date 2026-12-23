// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Live edits, deletions, and reactions of messages that this device does not
//! have yet, or knows only from another of the person's devices. Each waits
//! here, sealed, with who made it. A better source that brings the message
//! settles it, by the rules every host follows and by that source's date. Until
//! then it shows on the told copy, if there is one and it was in time by the
//! date that was told. So nothing that was told decides which message a change
//! reaches in the person's store.

use pigeon_core::{MemberId, MessageChange};
use prost::Message;
use rusqlite::params;

use super::fact::{Conversation, FactId, HistoryFact, MessageFact, MessageRef};
use super::join::recorded_at;
use super::merge::Merge;
use super::people::is_same_chat;
use super::record::{Author, original, verdict};
use super::rows::{Held, Rows};
use super::{HistoryError, HistoryOrigin};

/// The most edits and reactions of one device that wait for one message. A
/// deletion finds room past that.
const MAX_WAITING: usize = 100;
/// The most edits and reactions of one device that wait for any message.
const MAX_WAITING_OF_DEVICE: i64 = 1_000;
/// The most deletions. One takes far less room and matters more.
const MAX_DELETIONS_OF_DEVICE: i64 = 10_000;

pub(super) struct Pending {
    pub(super) change: HistoryFact,
    pub(super) by: Author,
    pub(super) conversation: Conversation,
    /// Whether the told copy shows it, or is gone because of it.
    pub(super) is_shown: bool,
    /// The same change, written for another message that it may be about.
    pub(super) twin: Option<FactId>,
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
    #[prost(bytes = "vec", optional, tag = "7")]
    twin: Option<Vec<u8>>,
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
            twin: self.twin.map(|twin| twin.0.to_vec()),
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
            twin: match wire.twin {
                Some(id) => Some(FactId(id.try_into().ok()?)),
                None => None,
            },
        })
    }

    /// `message` as filed in the chat of the change, if it is of that chat.
    fn in_chat(
        &self,
        rows: &Rows<'_>,
        message: &MessageFact,
    ) -> Result<Option<MessageFact>, HistoryError> {
        let is_same = is_same_chat(rows, &message.conversation, &self.conversation)?;
        Ok(is_same.then(|| MessageFact {
            conversation: self.conversation,
            ..message.clone()
        }))
    }

    fn is_by_sender_of(
        &self,
        rows: &Rows<'_>,
        message: &MessageFact,
    ) -> Result<bool, HistoryError> {
        let message = self.in_chat(rows, message)?;
        Ok(message
            .is_some_and(|message| original(&[message], &self.conversation, &self.by).is_some()))
    }

    /// Whether the change may be made to `message`, by its date.
    fn may_change(&self, rows: &Rows<'_>, message: &MessageFact) -> Result<bool, HistoryError> {
        let Some(message) = self.in_chat(rows, message)? else {
            return Ok(false);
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

    /// Keeps a change, or puts it in place of the same one.
    fn put_pending(&self, message: FactId, pending: &Pending) -> Result<(), HistoryError> {
        let called = pending.change.target().map(|target| self.called(target));
        let sealed = self.keys.seal_local("pending", &pending.encode())?;
        let name = self.pending_name(pending.change.id());
        self.db
            .prepare_cached(
                "INSERT INTO pending (name, about, bytes, maker, called)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (name) DO UPDATE SET bytes = excluded.bytes",
            )?
            .execute(params![
                name,
                self.pending_tag(message),
                sealed,
                self.maker_tag(pending),
                called,
            ])?;
        Ok(())
    }

    fn called(&self, message: &MessageRef) -> [u8; 16] {
        self.message_tag(message.group.as_ref(), &message.id)
    }

    /// When the sender's own deletion of `message` came that still waits for it.
    pub(super) fn waiting_deletion(
        &self,
        message: &MessageRef,
    ) -> Result<Option<i64>, HistoryError> {
        let waiting = self.pending(message.fact_id())?.into_iter();
        let deletions = waiting.filter(|pending| {
            matches!(pending.change, HistoryFact::Deletion(_))
                && pending.by.device == message.sender
        });
        Ok(deletions.map(|pending| recorded_at(&pending.change)).min())
    }

    /// Edits are counted apart from deletions, so they take no room from them.
    fn maker_tag(&self, pending: &Pending) -> [u8; 16] {
        let is_deletion = matches!(pending.change, HistoryFact::Deletion(_));
        let kind = [u8::from(is_deletion)];
        self.keys
            .tag("pending maker", &[pending.by.device.as_bytes(), &kind])
    }

    fn pending_name(&self, change: FactId) -> [u8; 16] {
        self.keys.tag("pending change", &[&change.0])
    }

    /// Whether the change waits already, or too many others of that device do.
    fn has_no_room(&self, message: FactId, pending: &Pending) -> Result<bool, HistoryError> {
        let mut same = self
            .db
            .prepare_cached("SELECT 1 FROM pending WHERE name = ?1")?;
        if same.exists([self.pending_name(pending.change.id())])? {
            return Ok(true);
        }
        let is_deletion = matches!(pending.change, HistoryFact::Deletion(_));
        let of_device: i64 = self
            .db
            .prepare_cached("SELECT count(*) FROM pending WHERE maker = ?1")?
            .query_row([self.maker_tag(pending)], |row| row.get(0))?;
        let most = if is_deletion {
            MAX_DELETIONS_OF_DEVICE
        } else {
            MAX_WAITING_OF_DEVICE
        };
        if of_device >= most && !pending.by.is_me {
            return Ok(true);
        }
        if is_deletion {
            return Ok(false);
        }
        let waiting = self.pending(message)?.into_iter();
        let of_device = waiting.filter(|other| other.by.device == pending.by.device);
        Ok(of_device.count() >= MAX_WAITING)
    }

    /// Forgets what waits for `message`, also where it was written for another.
    pub(super) fn forget_pending(&self, message: FactId) -> Result<(), HistoryError> {
        for pending in self.pending(message)? {
            self.forget_change(pending.change.id())?;
            pending
                .twin
                .map_or(Ok(()), |twin| self.forget_change(twin))?;
        }
        Ok(())
    }

    /// Forgets edits and reactions with the id of `message` from those who may
    /// change it, also where they wait for another message of theirs.
    pub(super) fn forget_waiting_changes(&self, message: &MessageFact) -> Result<(), HistoryError> {
        let mut statement = self
            .db
            .prepare_cached("SELECT bytes FROM pending WHERE called = ?1")?;
        let rows = statement.query_map([self.called(&message.reference)], |row| row.get(0))?;
        let sealed = rows.collect::<Result<Vec<Vec<u8>>, _>>()?;
        for sealed in sealed {
            let bytes = self.keys.open_local("pending", &sealed);
            let Some(pending) = bytes.and_then(|bytes| Pending::decode(&bytes)) else {
                continue;
            };
            let is_deletion = matches!(pending.change, HistoryFact::Deletion(_));
            if !is_deletion && pending.is_by_sender_of(self, message)? {
                self.forget_change(pending.change.id())?;
            }
        }
        Ok(())
    }

    fn forget_change(&self, change: FactId) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("DELETE FROM pending WHERE name = ?1")?
            .execute([self.pending_name(change)])?;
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
    /// Keeps a live change until a better source has its message. Nothing waits
    /// for a deleted one.
    pub(super) fn keep_pending(&mut self, pending: Pending) -> Result<(), HistoryError> {
        let Some(message) = pending.change.target().map(|target| target.fact_id()) else {
            return Ok(());
        };
        if self.is_deleted(message)? || self.rows.has_no_room(message, &pending)? {
            return Ok(());
        }
        if pending.is_shown {
            return self.show_pending(message, pending);
        }
        self.rows.put_pending(message, &pending)
    }

    /// Makes the change to the told copy of `message`.
    fn show_pending(&mut self, message: FactId, pending: Pending) -> Result<(), HistoryError> {
        if matches!(pending.change, HistoryFact::Deletion(_)) {
            if let Some(told) = self.rows.message(message)? {
                self.rows.forget_waiting_changes(&told)?;
            }
            self.rows.forget_pending(message)?;
            self.rows.put_pending(message, &pending)?;
            return self.forget_told(message);
        }
        self.rows.put_pending(message, &pending)?;
        self.rows.put(&Held {
            fact: pending.change,
            origin: HistoryOrigin::Device(pending.by.device),
            outbox: false,
        })
    }

    /// A device told of `message`. Shows what waited for it and was in time by
    /// the date it gave.
    pub(super) fn show_waiting(&mut self, message: &MessageFact) -> Result<(), HistoryError> {
        let id = message.reference.fact_id();
        for pending in self.rows.pending(id)? {
            if pending.is_shown || !pending.may_change(&self.rows, message)? {
                continue;
            }
            let is_deletion = matches!(pending.change, HistoryFact::Deletion(_));
            let is_shown = true;
            self.show_pending(
                id,
                Pending {
                    is_shown,
                    ..pending
                },
            )?;
            if is_deletion {
                break;
            }
        }
        Ok(())
    }

    /// Makes the changes that waited for message `id`, now that a better source
    /// has it. One that is refused may still be about its other message.
    pub(super) fn settle_pending(&mut self, id: FactId) -> Result<(), HistoryError> {
        let waiting = self.rows.pending(id)?;
        if waiting.is_empty() {
            return Ok(());
        }
        let Some(message) = self.rows.message(id)? else {
            return Ok(());
        };
        let twins: Vec<_> = waiting.iter().filter_map(|pending| pending.twin).collect();
        for pending in waiting {
            self.rows.forget_change(pending.change.id())?;
            if pending.may_change(&self.rows, &message)? {
                pending
                    .twin
                    .map_or(Ok(()), |twin| self.rows.forget_change(twin))?;
                self.apply(pending.change, HistoryOrigin::ThisDevice)?;
            }
        }
        if self.is_deleted(id)? {
            for twin in twins {
                self.rows.forget_change(twin)?;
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
