// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The time limits of ADR 0014, where the copies of several devices meet. A
//! person's devices can get one message at different times. A change counts from
//! the earliest, and is judged again when a device learns of an earlier one.
//!
//! That time only moves back, so a change found too late stays too late, and
//! devices agree once each has the same facts. An edit found too late is kept
//! and never shown. A deletion found too late is dropped, and the devices that
//! still have the message give it back to the store.

use std::collections::BTreeSet;

use pigeon_core::{EDIT_WINDOW_MS, MessageChange, MessageChangeRefusal};
use sha2::{Digest, Sha256};

use super::fact::{Conversation, EditFact, FactId, HistoryFact, MessageFact, MessageRef};
use super::join::{beats, recorded_at};
use super::media::is_copy_of;
use super::merge::Merge;
use super::rows::{Held, Rows};
use super::{HistoryError, HistoryOrigin};
use crate::change::{Original, check};

/// Whether a contact made `change` to `message` after the time limit. What this
/// person does to their own messages is never too late here.
pub(super) fn is_too_late(change: &HistoryFact, message: &MessageFact) -> bool {
    let kind = match change {
        HistoryFact::Edit(_) if !message.mine => MessageChange::Edit { empty_text: false },
        HistoryFact::Deletion(deletion) if !deletion.mine => MessageChange::Delete,
        _ => return false,
    };
    let sender = hex::encode(message.reference.sender.as_bytes());
    let original = Original {
        sender: &sender,
        recorded_at_ms: message.recorded_at_ms,
        deleted: false,
        has_attachments: false,
    };
    check(kind, original, &sender, recorded_at(change)) == Err(MessageChangeRefusal::WindowClosed)
}

/// Whether a contact used the id of one message for other words, too late for
/// an edit. Sooner than that, each device keeps the words it got.
fn is_reused(a: &MessageFact, b: &MessageFact) -> bool {
    !a.mine
        && !b.mine
        && a.content != b.content
        && a.recorded_at_ms.abs_diff(b.recorded_at_ms) > EDIT_WINDOW_MS
}

/// `message` as one of its own. Every device gives the same words the same id,
/// in the form of an id that a group takes.
pub(super) fn set_apart(message: &MessageFact) -> MessageFact {
    let words = HistoryFact::Message(MessageFact {
        reference: MessageRef {
            id: message.reference.id.to_ascii_uppercase(),
            ..message.reference.clone()
        },
        mine: false,
        group_person: None,
        conversation: Conversation::Group([0; 32]),
        recorded_at_ms: 0,
        sent_at_ms: 0,
        content: message.content.clone(),
    });
    let digest = Sha256::digest(words.encode().as_slice());
    MessageFact {
        reference: MessageRef {
            id: hex::encode_upper(&digest[..16]),
            ..message.reference.clone()
        },
        ..message.clone()
    }
}

pub(super) fn set_edit_apart(edit: &EditFact) -> EditFact {
    let mut digest = Sha256::new();
    digest.update(edit.edit_id.to_ascii_uppercase());
    digest.update([0]);
    digest.update(&edit.text);
    EditFact {
        edit_id: hex::encode_upper(&digest.finalize()[..16]),
        ..edit.clone()
    }
}

impl Rows<'_> {
    pub(super) fn message(&self, id: FactId) -> Result<Option<MessageFact>, HistoryError> {
        Ok(self.get(id)?.and_then(|held| match held.fact {
            HistoryFact::Message(message) => Some(message),
            _ => None,
        }))
    }

    pub(super) fn send_again(&self, fact: FactId) -> Result<(), HistoryError> {
        self.db
            .prepare_cached("UPDATE entries SET outbox = 1 WHERE name = ?1")?
            .execute([self.keys.name(fact).0])?;
        Ok(())
    }
}

impl Merge<'_> {
    /// Files two messages with one id as two, so that neither takes the place
    /// of the other: the earlier one keeps the id. Returns whether it did. The
    /// user may have deleted the earlier one where it was filed apart.
    pub(super) fn file_apart(
        &mut self,
        message: &MessageFact,
        origin: HistoryOrigin,
    ) -> Result<bool, HistoryError> {
        let id = message.reference.fact_id();
        let Some(held) = self.rows.get(id)?.filter(|held| !held.origin.is_word()) else {
            return Ok(false);
        };
        let HistoryFact::Message(first) = &held.fact else {
            return Ok(false);
        };
        if !is_reused(first, message) {
            return Ok(false);
        }
        if first.recorded_at_ms <= message.recorded_at_ms {
            if origin == HistoryOrigin::Store {
                self.rows.send_again(id)?;
            }
            self.add_apart(HistoryFact::Message(set_apart(message)), origin)?;
            return Ok(true);
        }
        let apart = set_apart(first);
        let is_unwanted = self.rows.is_removed(apart.reference.fact_id())?;
        for change in self.rows.changes_to(id)? {
            if let HistoryFact::Media(mut media) = change.fact.clone() {
                let is_of_first = match media.original {
                    Some(_) => is_copy_of(&media, first),
                    None => change.origin == held.origin,
                };
                if is_of_first {
                    self.rows.delete(&change.fact)?;
                    if is_unwanted {
                        self.drop_media(&change.fact)?;
                        continue;
                    }
                    media.target = apart.reference.clone();
                    self.rows.put(&Held {
                        fact: HistoryFact::Media(media),
                        origin: change.origin,
                        outbox: true,
                    })?;
                }
            }
        }
        self.state.read_again = true;
        self.add_apart(HistoryFact::Message(apart), held.origin)?;
        let id_apart = set_apart(message).reference.fact_id();
        if self.rows.is_removed(id_apart)? {
            self.rows.delete(&held.fact)?;
            self.remove_messages([id])?;
            return Ok(true);
        }
        self.rows.put(&Held {
            fact: HistoryFact::Message(message.clone()),
            origin,
            outbox: origin != HistoryOrigin::Store,
        })?;
        Ok(true)
    }

    /// Adds the id that each of these messages has where it is filed apart, so
    /// that what the user deletes goes from there too.
    pub(super) fn wherever_filed(
        &self,
        messages: impl IntoIterator<Item = FactId>,
    ) -> Result<BTreeSet<FactId>, HistoryError> {
        let mut all = BTreeSet::new();
        for id in messages {
            all.insert(id);
            if let Some(message) = self.rows.message(id)?.filter(|message| !message.mine) {
                all.insert(set_apart(&message).reference.fact_id());
            }
        }
        Ok(all)
    }

    /// The same for two edits with one id. Returns whether it did.
    pub(super) fn file_edit_apart(
        &mut self,
        edit: &EditFact,
        origin: HistoryOrigin,
    ) -> Result<bool, HistoryError> {
        let incoming = HistoryFact::Edit(edit.clone());
        let held = self.rows.get(incoming.id())?;
        let Some(held) = held.filter(|held| !held.origin.is_word()) else {
            return Ok(false);
        };
        let HistoryFact::Edit(first) = &held.fact else {
            return Ok(false);
        };
        if first.text == edit.text {
            return Ok(false);
        }
        let (apart, apart_origin) = if beats(&incoming, &held.fact) {
            self.rows.put(&Held {
                fact: incoming,
                origin,
                outbox: origin != HistoryOrigin::Store,
            })?;
            (first, held.origin)
        } else {
            if origin == HistoryOrigin::Store {
                self.rows.send_again(held.fact.id())?;
            }
            (edit, origin)
        };
        self.add_apart(HistoryFact::Edit(set_edit_apart(apart)), apart_origin)?;
        Ok(true)
    }

    /// A contact can guess the id and use it too. The older words get it then,
    /// and nothing more is filed, so one message never leads to another.
    fn add_apart(&mut self, fact: HistoryFact, origin: HistoryOrigin) -> Result<(), HistoryError> {
        let id = fact.id();
        let held = self.rows.get(id)?.filter(|held| !held.origin.is_word());
        let is_taken = held.as_ref().is_some_and(|held| match (&held.fact, &fact) {
            (HistoryFact::Message(held), HistoryFact::Message(new)) => held.content != new.content,
            (HistoryFact::Edit(held), HistoryFact::Edit(new)) => held.text != new.text,
            _ => true,
        });
        if let Some(held) = held.as_ref().filter(|_| is_taken) {
            if beats(&fact, &held.fact) {
                self.rows.put(&Held {
                    fact,
                    origin,
                    outbox: true,
                })?;
            }
            return Ok(());
        }
        if let (HistoryFact::Message(message), Some(deletion)) =
            (&fact, self.rows.get(FactId::deletion_of(id))?)
        {
            if is_too_late(&deletion.fact, message) {
                self.undo_deletion(&deletion.fact, id)?;
            }
        }
        self.apply(fact, origin)?;
        let after = self.rows.get(id)?;
        let store_has_it = held
            .is_some_and(|held| !held.outbox && after.is_some_and(|after| after.fact == held.fact));
        if !store_has_it {
            self.rows.send_again(id)?;
        }
        Ok(())
    }

    /// Drops a deletion that came too late for `message`. The store may have
    /// given changes of the message that went with it, so it is read again.
    pub(super) fn undo_deletion(
        &mut self,
        deletion: &HistoryFact,
        message: FactId,
    ) -> Result<(), HistoryError> {
        self.rows.delete(deletion)?;
        self.state.read_again |= self.rows.keep_in_store(message)?;
        Ok(())
    }

    /// Gives the store a message and all that changes it. The device that wrote
    /// a deletion removed them there first.
    pub(super) fn give_back(&mut self, message: FactId) -> Result<(), HistoryError> {
        self.rows.send_again(message)?;
        for held in self.rows.changes_to(message)? {
            self.rows.send_again(held.fact.id())?;
            if let HistoryFact::Media(media) = &held.fact {
                for locator in media.copy.pointer().chunk_locators() {
                    self.rows
                        .db
                        .prepare_cached("UPDATE media SET outbox = 1 WHERE locator = ?1")?
                        .execute([locator])?;
                }
            }
        }
        Ok(())
    }
}
