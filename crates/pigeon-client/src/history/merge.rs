// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How facts combine. The outcome depends only on which facts a device holds,
//! never on the order they came in, so devices that lose, repeat, or reorder
//! entries still agree once each has them all.
//!
//! Two devices can hold different copies of one fact, because each writes when
//! it got a message. [`join`] picks between copies by a total order, and a
//! device puts its copy in the store only when that beats the copy there, so
//! devices stop writing once they agree.

use std::collections::BTreeSet;

use super::fact::{
    DeletionFact, FactId, HistoryFact, MediaFact, MessageRef, Place, REMOVED_PER_FACT, may_change,
};
use super::join::{beats, earliest, join, recorded_at};
use super::late::is_too_late;
use super::media::{is_copy_of, is_same_copy};
use super::removals::Removal;
use super::rows::{Held, Rows, message_of};
use super::state::State;
use super::{HistoryError, HistoryOrigin};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applied {
    Kept,
    /// A deletion already covers it, so nothing keeps it and the store may
    /// drop it.
    Dead,
    /// It claims to change a message its writer did not send.
    Refused,
    /// A contact made it after the time limit, by the date of this device's
    /// copy of the message.
    TooLate,
}

pub(super) struct Merge<'a> {
    pub(super) rows: Rows<'a>,
    pub(super) state: &'a mut State,
}

impl Merge<'_> {
    pub(super) fn apply(
        &mut self,
        fact: HistoryFact,
        origin: HistoryOrigin,
    ) -> Result<Applied, HistoryError> {
        let id = fact.id();
        let message = fact.target().map_or(id, MessageRef::fact_id);
        let applied = self.apply_new(fact, origin)?;
        if applied == Applied::Dead && origin == HistoryOrigin::Store {
            self.queue(Removal::Fact(id), message)?;
            self.rows.send_again(FactId::deletion_of(message))?;
        }
        Ok(applied)
    }

    fn apply_new(
        &mut self,
        fact: HistoryFact,
        origin: HistoryOrigin,
    ) -> Result<Applied, HistoryError> {
        match &fact {
            HistoryFact::Message(message) => {
                let id = message.reference.fact_id();
                if self.rows.is_removed(id)? {
                    return Ok(Applied::Dead);
                }
                if let Some(deletion) = self.rows.get(FactId::deletion_of(id))? {
                    if origin != HistoryOrigin::Store || !is_too_late(&deletion.fact, message) {
                        if !origin.is_word() {
                            self.place_deletion(deletion, fact.place())?;
                        }
                        return Ok(Applied::Dead);
                    }
                    self.undo_deletion(&deletion.fact, id)?;
                }
                if !origin.is_word() {
                    if !self.file_apart(message, origin)? {
                        self.store(fact, origin)?;
                    }
                    self.settle_pending(id)?;
                    return Ok(Applied::Kept);
                }
                if self.is_told_deleted(id)? {
                    return Ok(Applied::Dead);
                }
                if self.rows.get(id)?.is_none() {
                    let message = message.clone();
                    self.store(fact, origin)?;
                    self.show_waiting(&message)?;
                }
                return Ok(Applied::Kept);
            }
            HistoryFact::Edit(edit) if !may_change(&edit.from, edit.target.sender()) => {
                return Ok(Applied::Refused);
            }
            HistoryFact::Edit(edit)
                if !origin.is_word() && self.file_edit_apart(edit, origin)? =>
            {
                return Ok(Applied::Kept);
            }
            HistoryFact::Edit(_) | HistoryFact::Reaction(_) | HistoryFact::Media(_) => {
                let target = fact.target().map(|target| target.fact_id());
                if let Some(target) = target {
                    if self.is_deleted(target)? {
                        self.drop_media(&fact)?;
                        return Ok(Applied::Dead);
                    }
                }
            }
            HistoryFact::Deletion(deletion) => return self.delete(deletion.clone(), origin),
            HistoryFact::Removed(messages) => {
                for message in messages {
                    if self.rows.remove(*message)? {
                        self.purge(*message, true)?;
                    }
                }
            }
            HistoryFact::HistoryDeleted { .. } => return self.delete_all(fact, origin),
            HistoryFact::ReadUpTo { at_ms: at, .. }
            | HistoryFact::GroupName {
                updated_at_ms: at, ..
            } if self.state.deleted_up_to_ms >= Some(*at) => return Ok(Applied::Dead),
            HistoryFact::Contact(contact)
                if self.state.deleted_up_to_ms >= Some(contact.updated_at_ms) =>
            {
                return Ok(Applied::Dead);
            }
            HistoryFact::ReadUpTo { .. }
            | HistoryFact::GroupName { .. }
            | HistoryFact::Contact(_) => {}
        }
        self.store(fact, origin)?;
        Ok(Applied::Kept)
    }

    /// Whether `message` was deleted, for everyone or only for this person.
    pub(super) fn is_deleted(&self, message: FactId) -> Result<bool, HistoryError> {
        Ok(self.rows.is_removed(message)? || self.rows.get(FactId::deletion_of(message))?.is_some())
    }

    /// Keeps `incoming`, or what it and the copy already held make together. The
    /// word of another device stands only until a better source speaks: it
    /// changes no copy, and is not joined with one.
    fn store(&mut self, incoming: HistoryFact, origin: HistoryOrigin) -> Result<(), HistoryError> {
        let from_store = origin == HistoryOrigin::Store;
        let mut held = self.rows.get(incoming.id())?;
        if let HistoryFact::Media(media) = &incoming {
            let message = self.rows.message(media.target.fact_id())?;
            let is_of_message =
                |media: &MediaFact| message.as_ref().is_none_or(|of| is_copy_of(media, of));
            if !is_of_message(media) {
                return Ok(());
            }
            held = held.filter(|held| match &held.fact {
                HistoryFact::Media(held) => is_of_message(held),
                _ => true,
            });
        }
        let held = match held {
            Some(_) if origin.is_word() => return Ok(()),
            Some(held) if held.origin.is_word() => {
                self.drop_told_changes(incoming.id())?;
                None
            }
            held => held,
        };
        let Some(held) = held else {
            return self.rows.put(&Held {
                fact: incoming,
                origin,
                outbox: !from_store,
            });
        };
        let joined = Held {
            fact: join(&held, &incoming, &origin),
            origin: if origin == HistoryOrigin::ThisDevice {
                origin
            } else {
                held.origin
            },
            outbox: false,
        };
        let outbox = if from_store {
            beats(&joined.fact, &incoming)
        } else {
            held.outbox || joined.fact != held.fact
        };
        let outbox = outbox || held.outbox && matches!(held.fact, HistoryFact::Deletion(_));
        for copy in [&held.fact, &incoming] {
            if !is_same_copy(copy, &joined.fact) {
                self.drop_media(copy)?;
            }
        }
        if joined.fact == held.fact && joined.origin == held.origin && outbox == held.outbox {
            return Ok(());
        }
        self.rows.put(&Held { outbox, ..joined })
    }

    /// The sender deleted a message for everyone. The message goes, and the
    /// deletion takes its place in the chat.
    fn delete(
        &mut self,
        mut deletion: DeletionFact,
        origin: HistoryOrigin,
    ) -> Result<Applied, HistoryError> {
        if !may_change(&deletion.from, deletion.target.sender()) {
            return Ok(Applied::Refused);
        }
        let target = deletion.target.fact_id();
        if self.rows.is_removed(target)? {
            return Ok(Applied::Dead);
        }
        let came_at = deletion.recorded_at_ms;
        if let Some(waiting) = self.rows.waiting_deletion(&deletion.target)? {
            deletion.recorded_at_ms = came_at.min(waiting);
        }
        let held = self.rows.get(target)?;
        let place = match held.filter(|held| !held.origin.is_word()) {
            Some(Held {
                fact: HistoryFact::Message(message),
                ..
            }) if is_too_late(&HistoryFact::Deletion(deletion.clone()), &message) => {
                if origin == HistoryOrigin::Store {
                    self.give_back(target)?;
                }
                return Ok(Applied::TooLate);
            }
            held => held.and_then(|held| held.fact.place()),
        };
        let is_erased = self.purge(target, false)?;
        let told = deletion.place;
        deletion.place = earliest(told, place);
        let is_news = is_erased || deletion.place != told || deletion.recorded_at_ms != came_at;
        let id = HistoryFact::Deletion(deletion.clone()).id();
        self.store(HistoryFact::Deletion(deletion), origin)?;
        if is_news && origin == HistoryOrigin::Store {
            self.rows.send_again(id)?;
        }
        Ok(Applied::Kept)
    }

    fn place_deletion(&mut self, held: Held, place: Option<Place>) -> Result<(), HistoryError> {
        let HistoryFact::Deletion(deletion) = held.fact else {
            return Ok(());
        };
        let place = earliest(deletion.place, place);
        if place == deletion.place {
            return Ok(());
        }
        self.rows.put(&Held {
            fact: HistoryFact::Deletion(DeletionFact { place, ..deletion }),
            origin: held.origin,
            outbox: true,
        })
    }

    /// Everything this device holds goes. It also names each message it
    /// drops, so a device that gets one of them later drops it too.
    fn delete_all(
        &mut self,
        fact: HistoryFact,
        origin: HistoryOrigin,
    ) -> Result<Applied, HistoryError> {
        let HistoryFact::HistoryDeleted {
            id,
            at_ms,
            dead_keys,
        } = &fact
        else {
            return Ok(Applied::Refused);
        };
        let at_ms = *at_ms;
        if self.state.recovery.passed_wipes.contains(id) {
            return Ok(Applied::Kept);
        }
        let asked_here = origin == HistoryOrigin::ThisDevice;
        self.state.recovery.note_wipe(*id, at_ms, asked_here);
        if self.rows.get(fact.id())?.is_some() {
            self.store(fact, origin)?;
            return Ok(Applied::Kept);
        }
        self.state.deleted_up_to_ms = self.state.deleted_up_to_ms.max(Some(at_ms));
        self.state.takes_after_ms = self.state.takes_after_ms.max(Some(at_ms));
        for key in dead_keys {
            if !self.state.dead_keys.contains(key) {
                self.state.dead_keys.push(*key);
            }
        }
        self.state.waiting.retain(|key| !dead_keys.contains(key));
        let mut messages = BTreeSet::new();
        let mut registers = Vec::new();
        let mut handed_over = Vec::new();
        self.rows.each(|held| match &held.fact {
            HistoryFact::Removed(_) | HistoryFact::HistoryDeleted { .. } => {}
            _ if !asked_here && held.origin.is_word() => {
                if recorded_at(&held.fact) <= at_ms {
                    handed_over.push(held.fact);
                }
            }
            HistoryFact::ReadUpTo { .. }
            | HistoryFact::GroupName { .. }
            | HistoryFact::Contact(_) => {
                if asked_here || recorded_at(&held.fact) <= at_ms {
                    registers.push(held.fact);
                }
            }
            _ => {
                if asked_here || got_by(&held, HistoryOrigin::ThisDevice, at_ms) {
                    messages.insert(message_of(&held));
                }
            }
        })?;
        self.rows
            .forget_pending_until((!asked_here).then_some(at_ms))?;
        for fact in handed_over {
            self.rows.delete(&fact)?;
        }
        for register in registers {
            self.rows.delete(&register)?;
            self.queue(Removal::Fact(register.id()), register.id())?;
        }
        self.store(fact, origin)?;
        self.remove_messages(messages)?;
        self.rows.send_all_again()?;
        Ok(Applied::Kept)
    }

    /// Finishes [`Merge::delete_all`] on the device where the user asked, with
    /// what other devices had put in the store by then.
    pub(super) fn delete_what_came_from_the_store(&mut self) -> Result<(), HistoryError> {
        let Some(at_ms) = self.state.deleted_up_to_ms else {
            return Ok(());
        };
        let mut messages = BTreeSet::new();
        self.rows.each(|held| {
            if got_by(&held, HistoryOrigin::Store, at_ms) {
                messages.insert(message_of(&held));
            }
        })?;
        self.remove_messages(messages)
    }

    /// Forgets the deletions that were meant for one store, so that they touch
    /// nothing in another. What was deleted here stays deleted here.
    pub(super) fn leave_store(&mut self) -> Result<(), HistoryError> {
        self.rows.forget_removals()?;
        self.forget_wipe()
    }

    /// Forgets that this person once deleted everything, so that it touches
    /// nothing in a backup this device was no part of. The messages stay gone.
    /// A deletion that never reached the store retires no keys.
    pub(super) fn forget_wipe(&mut self) -> Result<(), HistoryError> {
        let mut markers = Vec::new();
        self.rows.each(|held| {
            if matches!(held.fact, HistoryFact::HistoryDeleted { .. }) {
                markers.push(held.fact);
            }
        })?;
        for marker in markers {
            if let HistoryFact::HistoryDeleted { id, dead_keys, .. } = &marker {
                self.state.recovery.passed_wipes.push(*id);
                if self.state.wipe.as_ref().map(|key| key.id().0) == Some(*id) {
                    self.state.dead_keys.retain(|key| !dead_keys.contains(key));
                }
            }
            self.rows.delete(&marker)?;
        }
        self.state.wipe = None;
        self.state.recovery.wipe = None;
        self.state.deleted_up_to_ms = None;
        Ok(())
    }

    /// Drops messages from this person's history on every device.
    pub(super) fn remove_messages(
        &mut self,
        messages: impl IntoIterator<Item = FactId>,
    ) -> Result<(), HistoryError> {
        let messages: Vec<FactId> = self.wherever_filed(messages)?.into_iter().collect();
        for part in messages.chunks(REMOVED_PER_FACT) {
            self.apply(
                HistoryFact::Removed(part.to_vec()),
                HistoryOrigin::ThisDevice,
            )?;
        }
        Ok(())
    }

    /// Deletes a message and all that changes it, here and from the store.
    /// Returns whether there was anything.
    pub(super) fn purge(
        &mut self,
        message: FactId,
        and_deletion: bool,
    ) -> Result<bool, HistoryError> {
        if let Some(message) = self.rows.message(message)? {
            self.rows.forget_waiting_changes(&message)?;
        }
        self.rows.forget_pending(message)?;
        let mut dead = self.rows.changes_to(message)?;
        dead.retain(|held| and_deletion || !matches!(held.fact, HistoryFact::Deletion(_)));
        dead.extend(self.rows.get(message)?);
        for held in &dead {
            self.rows.delete(&held.fact)?;
            self.queue(Removal::Fact(held.fact.id()), message)?;
            self.drop_media(&held.fact)?;
        }
        Ok(!dead.is_empty())
    }

    pub(super) fn drop_media(&mut self, fact: &HistoryFact) -> Result<(), HistoryError> {
        if let HistoryFact::Media(media) = fact {
            for locator in media.copy.pointer().chunk_locators() {
                self.rows
                    .db
                    .prepare_cached("DELETE FROM media WHERE locator = ?1")?
                    .execute([locator])?;
                self.queue(Removal::Media(*locator), media.target.fact_id())?;
            }
        }
        Ok(())
    }

    /// Has the store drop something that goes with `message`.
    pub(super) fn queue(&mut self, removal: Removal, message: FactId) -> Result<(), HistoryError> {
        if self.state.store_used {
            self.rows.queue_removal(&removal, Some(message))?;
        }
        Ok(())
    }
}

/// Whether a message, or a change to one, came from `origin` and was recorded by
/// `at_ms`. A kept attachment has no time and goes with its message.
fn got_by(held: &Held, origin: HistoryOrigin, at_ms: i64) -> bool {
    let dated = matches!(
        held.fact,
        HistoryFact::Message(_)
            | HistoryFact::Edit(_)
            | HistoryFact::Reaction(_)
            | HistoryFact::Deletion(_)
    );
    dated && held.origin == origin && recorded_at(&held.fact) <= at_ms
}
