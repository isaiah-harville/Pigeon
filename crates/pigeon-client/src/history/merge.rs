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

use std::cmp::Ordering;
use std::collections::BTreeSet;

use super::fact::{may_change, DeletionFact, FactId, HistoryFact, Place, REMOVED_PER_FACT};
use super::rows::{message_of, Held, Removal, Rows};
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
        let applied = self.apply_new(fact, origin)?;
        if applied == Applied::Dead && origin == HistoryOrigin::Store {
            self.queue(Removal::Fact(id))?;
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
                    if !origin.is_word() {
                        self.place_deletion(deletion, fact.place())?;
                    }
                    return Ok(Applied::Dead);
                }
                if !origin.is_word() {
                    let message = message.clone();
                    self.store(fact, origin)?;
                    self.settle_pending(&message)?;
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
            HistoryFact::Edit(_) | HistoryFact::Reaction(_) | HistoryFact::Media(_) => {
                let target = fact.target().map(|target| target.fact_id());
                if let Some(target) = target {
                    if self.rows.is_removed(target)?
                        || self.rows.get(FactId::deletion_of(target))?.is_some()
                    {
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
                return Ok(Applied::Dead)
            }
            HistoryFact::ReadUpTo { .. }
            | HistoryFact::GroupName { .. }
            | HistoryFact::Contact(_) => {}
        }
        self.store(fact, origin)?;
        Ok(Applied::Kept)
    }

    /// Keeps `incoming`, or what it and the copy already held make together. The
    /// word of another device stands only until a better source speaks: it
    /// changes no copy, and is not joined with one.
    fn store(&mut self, incoming: HistoryFact, origin: HistoryOrigin) -> Result<(), HistoryError> {
        let from_store = origin == HistoryOrigin::Store;
        let held = match self.rows.get(incoming.id())? {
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
        if joined.fact != held.fact {
            self.drop_media(&held.fact)?;
        } else if joined.fact != incoming {
            self.drop_media(&incoming)?;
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
        let place = self
            .rows
            .get(target)?
            .filter(|held| !held.origin.is_word())
            .and_then(|held| held.fact.place());
        self.purge(target, false)?;
        let told = deletion.place;
        deletion.place = earliest(told, place);
        let learned = deletion.place != told;
        let id = HistoryFact::Deletion(deletion.clone()).id();
        self.store(HistoryFact::Deletion(deletion), origin)?;
        if learned && origin == HistoryOrigin::Store {
            if let Some(held) = self.rows.get(id)? {
                self.rows.put(&Held {
                    outbox: true,
                    ..held
                })?;
            }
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
            at_ms, dead_keys, ..
        } = &fact
        else {
            return Ok(Applied::Refused);
        };
        let at_ms = *at_ms;
        if self.rows.get(fact.id())?.is_some() {
            self.store(fact, origin)?;
            return Ok(Applied::Kept);
        }
        self.state.deleted_up_to_ms = self.state.deleted_up_to_ms.max(Some(at_ms));
        for key in dead_keys {
            if !self.state.dead_keys.contains(key) {
                self.state.dead_keys.push(*key);
            }
        }
        self.state.waiting.retain(|key| !dead_keys.contains(key));
        // The device where the user asked shows nothing afterwards. Another one
        // drops what it got itself by then, and names it for the rest. It leaves
        // what came from the store: the asking device read that before it
        // emptied the store, and later entries were put there after.
        let asked_here = origin == HistoryOrigin::ThisDevice;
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
            self.queue(Removal::Fact(register.id()))?;
        }
        self.store(fact, origin)?;
        self.remove_messages(messages)?;
        // The store was emptied, so it needs whatever is left.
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
        let mut markers = Vec::new();
        self.rows.each(|held| {
            if matches!(held.fact, HistoryFact::HistoryDeleted { .. }) {
                markers.push(held.fact);
            }
        })?;
        for marker in markers {
            self.rows.delete(&marker)?;
        }
        self.rows.forget_removals()?;
        self.state.wipe = None;
        self.state.deleted_up_to_ms = None;
        Ok(())
    }

    /// Drops messages from this person's history on every device.
    pub(super) fn remove_messages(
        &mut self,
        messages: impl IntoIterator<Item = FactId>,
    ) -> Result<(), HistoryError> {
        let mut messages: Vec<FactId> = messages.into_iter().collect();
        messages.sort_unstable();
        for part in messages.chunks(REMOVED_PER_FACT) {
            self.apply(
                HistoryFact::Removed(part.to_vec()),
                HistoryOrigin::ThisDevice,
            )?;
        }
        Ok(())
    }

    /// Deletes a message and all that changes it, here and from the store.
    pub(super) fn purge(
        &mut self,
        message: FactId,
        and_deletion: bool,
    ) -> Result<(), HistoryError> {
        self.rows.forget_pending(message)?;
        let mut dead = self.rows.changes_to(message)?;
        dead.retain(|held| and_deletion || !matches!(held.fact, HistoryFact::Deletion(_)));
        dead.extend(self.rows.get(message)?);
        for held in dead {
            self.rows.delete(&held.fact)?;
            self.queue(Removal::Fact(held.fact.id()))?;
            self.drop_media(&held.fact)?;
        }
        Ok(())
    }

    fn drop_media(&mut self, fact: &HistoryFact) -> Result<(), HistoryError> {
        if let HistoryFact::Media(media) = fact {
            for locator in media.copy.pointer().chunk_locators() {
                self.rows
                    .db
                    .prepare_cached("DELETE FROM media WHERE locator = ?1")?
                    .execute([locator])?;
                self.queue(Removal::Media(*locator))?;
            }
        }
        Ok(())
    }

    pub(super) fn queue(&mut self, removal: Removal) -> Result<(), HistoryError> {
        if self.state.store_used {
            self.rows.queue_removal(&removal)?;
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

/// What two copies of one fact make together.
fn join(held: &Held, incoming: &HistoryFact, origin: &HistoryOrigin) -> HistoryFact {
    use HistoryFact::{Deletion, Edit, Message, Reaction};
    let here = |origin: &HistoryOrigin| *origin == HistoryOrigin::ThisDevice;
    let (first, second) = (&held.fact, incoming);
    let better = if beats(second, first) { second } else { first };
    match (first, second) {
        (Deletion(a), Deletion(b)) => {
            let Deletion(better) = better else {
                return better.clone();
            };
            Deletion(DeletionFact {
                place: earliest(a.place, b.place),
                ..better.clone()
            })
        }
        // What this device got from the sender itself stands. A copy from
        // elsewhere only says that another device had it sooner.
        (Message(_) | Edit(_) | Reaction(_), _) if here(&held.origin) != here(origin) => {
            let (own, other) = if here(origin) {
                (second, first)
            } else {
                (first, second)
            };
            recorded_by(own, recorded_at(own).min(recorded_at(other)))
        }
        _ => better.clone(),
    }
}

/// Whether the store should hold `ours` instead of `theirs`. A total order,
/// so two devices never both answer yes.
fn beats(ours: &HistoryFact, theirs: &HistoryFact) -> bool {
    let by_bytes = || ours.encode().cmp(&theirs.encode());
    let (ours_at, theirs_at) = (recorded_at(ours), recorded_at(theirs));
    let order = match ours {
        HistoryFact::ReadUpTo { .. } | HistoryFact::Contact(_) | HistoryFact::GroupName { .. } => {
            theirs_at.cmp(&ours_at)
        }
        HistoryFact::Deletion(ours) => {
            let place = |fact: &HistoryFact| fact.place().map(|place| (place.at_ms, place));
            let theirs_place = place(theirs);
            let ours_place = ours.place.map(|place| (place.at_ms, place));
            ours_at
                .cmp(&theirs_at)
                .then_with(|| match (ours_place, theirs_place) {
                    (Some(ours), Some(theirs)) => ours.cmp(&theirs),
                    (ours, theirs) => theirs.is_some().cmp(&ours.is_some()),
                })
        }
        _ => ours_at.cmp(&theirs_at),
    };
    order.then_with(by_bytes) == Ordering::Less
}

fn earliest(a: Option<Place>, b: Option<Place>) -> Option<Place> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

pub(super) fn recorded_at(fact: &HistoryFact) -> i64 {
    match fact {
        HistoryFact::Message(message) => message.recorded_at_ms,
        HistoryFact::Edit(edit) => edit.recorded_at_ms,
        HistoryFact::Reaction(reaction) => reaction.recorded_at_ms,
        HistoryFact::Deletion(deletion) => deletion.recorded_at_ms,
        HistoryFact::ReadUpTo { at_ms, .. } | HistoryFact::HistoryDeleted { at_ms, .. } => *at_ms,
        HistoryFact::Contact(contact) => contact.updated_at_ms,
        HistoryFact::GroupName { updated_at_ms, .. } => *updated_at_ms,
        HistoryFact::Media(_) | HistoryFact::Removed(_) => 0,
    }
}

fn recorded_by(fact: &HistoryFact, at_ms: i64) -> HistoryFact {
    let mut fact = fact.clone();
    match &mut fact {
        HistoryFact::Message(message) => message.recorded_at_ms = at_ms,
        HistoryFact::Edit(edit) => edit.recorded_at_ms = at_ms,
        HistoryFact::Reaction(reaction) => reaction.recorded_at_ms = at_ms,
        _ => {}
    }
    fact
}
