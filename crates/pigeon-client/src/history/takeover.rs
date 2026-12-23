// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking in history that an older device of the same person handed over.
//!
//! The new device has no proof that the older one tells the truth. So nothing
//! in a bundle changes, deletes, or hides what this device got from a sender or
//! from the person's own store, and nothing of it reaches that store.

use std::collections::BTreeSet;

use pigeon_core::{MemberId, PersonId};
use prost::encoding::{decode_key, skip_field, DecodeContext};
use prost::Message;

use super::fact::{may_change, ContactFact, Conversation, DeletionFact, FactId, HistoryFact};
use super::handover::{WireBundle, FORMAT};
use super::key::{EntryKeys, HistoryKey};
use super::merge::{Applied, Merge};
use super::people::{is_same_chat, People};
use super::rows::Held;
use super::seal::EntryName;
use super::{History, HistoryError, HistoryOrigin};

/// What a new device accepts as one bundle.
pub(crate) const MAX_BUNDLE_BYTES: u64 = 8 * 1024 * 1024;
/// Contacts a device keeps on the word of others. Many are read again for every
/// message, and only a dishonest device sends more.
const MAX_CONTACTS: usize = 10_000;
/// Less than any sealed entry takes.
const MIN_ENTRY_BYTES: usize = 64;

impl History {
    /// Takes in a bundle from the older device `from`. Returns how many messages
    /// it held, or `None` for one this version cannot read. Taking it in again
    /// changes nothing.
    pub(crate) fn take_over(
        &mut self,
        bytes: &[u8],
        key: &HistoryKey,
        from: MemberId,
        now_ms: i64,
    ) -> Result<Option<u64>, HistoryError> {
        let Some(bundle) = decode(bytes) else {
            return Ok(None);
        };
        let keys = EntryKeys::of(key);
        self.change(|merge| {
            let mut taking = Taking::load(merge, from, now_ms)?;
            let is_empty = bundle.entries.is_empty();
            let mut is_readable = false;
            let mut opened = 0;
            for entry in bundle.entries {
                let Ok(name) = entry.name.try_into().map(EntryName) else {
                    continue;
                };
                let Some(fact) = keys
                    .open(name, &entry.bytes)
                    .and_then(|plaintext| HistoryFact::decode(&plaintext))
                    .filter(|fact| keys.name(fact.id()) == name)
                else {
                    continue;
                };
                is_readable = true;
                opened += u64::from(matches!(fact, HistoryFact::Message(_)));
                merge.take_from_device(fact, &mut taking)?;
            }
            if !is_empty && !is_readable {
                return Ok(None);
            }
            Ok(Some(bundle.messages.min(opened)))
        })
    }
}

fn decode(bytes: &[u8]) -> Option<WireBundle> {
    if fields(bytes)? > bytes.len() / MIN_ENTRY_BYTES + 2 {
        return None;
    }
    let bundle = WireBundle::decode(bytes).ok()?;
    (bundle.format == FORMAT).then_some(bundle)
}

/// How many fields the message has. Decoding takes memory for each, however
/// short it is.
fn fields(mut bytes: &[u8]) -> Option<usize> {
    let mut fields = 0;
    while !bytes.is_empty() {
        let (tag, wire_type) = decode_key(&mut bytes).ok()?;
        skip_field(wire_type, tag, &mut bytes, DecodeContext::default()).ok()?;
        fields += 1;
    }
    Some(fields)
}

/// A time another device states, or `None` for one that no clock shows.
fn stated(at_ms: i64, now_ms: i64) -> Option<i64> {
    (at_ms >= 0).then(|| at_ms.min(now_ms))
}

/// What one bundle is held against. Nothing in the bundle changes it, so it is
/// read once: a bundle can hold many thousands of entries.
struct Taking {
    from: MemberId,
    now_ms: i64,
    people: People,
    known: BTreeSet<PersonId>,
    ephemeral: BTreeSet<Conversation>,
    contacts_left: usize,
}

impl Taking {
    fn load(merge: &Merge<'_>, from: MemberId, now_ms: i64) -> Result<Self, HistoryError> {
        let people = People::load(&merge.rows)?;
        let contacts = merge.rows.contacts()?;
        let told = contacts.iter().filter(|held| held.origin.is_word());
        let ephemeral = merge.state.ephemeral.iter();
        Ok(Self {
            from,
            now_ms,
            known: known_people(&contacts, &people),
            ephemeral: ephemeral.map(|chat| people.chat(*chat)).collect(),
            contacts_left: MAX_CONTACTS.saturating_sub(told.count()),
            people,
        })
    }

    fn is_ephemeral(&self, chat: &Conversation) -> bool {
        self.ephemeral.contains(&self.people.chat(*chat))
    }

    /// Whether a contact entry says nothing that this device knows better.
    fn takes(&mut self, contact: &ContactFact) -> bool {
        let is_known = self.known.contains(&self.people.person(contact.person));
        if contact.writer != self.from || is_known || self.contacts_left == 0 {
            return false;
        }
        self.contacts_left -= 1;
        true
    }
}

impl Merge<'_> {
    fn take_from_device(
        &mut self,
        fact: HistoryFact,
        taking: &mut Taking,
    ) -> Result<Applied, HistoryError> {
        let from = taking.from;
        let Some(fact) = with_stated_time(fact, taking.now_ms) else {
            return Ok(Applied::Refused);
        };
        match &fact {
            HistoryFact::Message(message) => {
                let is_deleted = self.state.deleted_up_to_ms >= Some(message.recorded_at_ms);
                if is_deleted || taking.is_ephemeral(&message.conversation) {
                    return Ok(Applied::Dead);
                }
            }
            HistoryFact::Edit(_) | HistoryFact::Reaction(_) => {
                if !self.is_word_of(from, &fact)? {
                    return Ok(Applied::Refused);
                }
            }
            HistoryFact::Deletion(deletion) => {
                let is_senders = may_change(&deletion.from, deletion.target.sender());
                if !is_senders || !self.is_word_of(from, &fact)? {
                    return Ok(Applied::Refused);
                }
                return self.drop_handed_over(deletion.target.fact_id());
            }
            HistoryFact::ReadUpTo { conversation, .. } => {
                if taking.is_ephemeral(conversation) {
                    return Ok(Applied::Dead);
                }
            }
            HistoryFact::GroupName { .. } => {}
            HistoryFact::Contact(contact) => {
                if !taking.takes(contact) {
                    return Ok(Applied::Refused);
                }
            }
            HistoryFact::Media(_)
            | HistoryFact::Removed(_)
            | HistoryFact::HistoryDeleted { .. } => return Ok(Applied::Refused),
        }
        self.apply(fact, HistoryOrigin::Device(from))
    }

    /// Whether the message that `change` is about is here only because `device`
    /// said so.
    fn is_word_of(&self, device: MemberId, change: &HistoryFact) -> Result<bool, HistoryError> {
        let target = change.target().map(|target| target.fact_id());
        let held = target.map(|id| self.rows.get(id)).transpose()?.flatten();
        Ok(held.is_some_and(|held| held.origin == HistoryOrigin::Device(device)))
    }

    /// Drops a message that a device handed over, on that device's word. It stays
    /// if this device has a change to it from elsewhere.
    fn drop_handed_over(&mut self, message: FactId) -> Result<Applied, HistoryError> {
        let changes = self.rows.changes_to(message)?;
        if !changes.iter().all(|held| held.origin.is_word()) {
            return Ok(Applied::Refused);
        }
        for held in changes.into_iter().chain(self.rows.get(message)?) {
            self.rows.delete(&held.fact)?;
        }
        Ok(Applied::Kept)
    }

    /// The sender deleted a message that is here only on a device's word. The
    /// deletion stays as a mark against that word, and never leaves this device.
    pub(super) fn drop_told(
        &mut self,
        deletion: DeletionFact,
        origin: HistoryOrigin,
    ) -> Result<(), HistoryError> {
        let message = deletion.target.fact_id();
        let changes = self.rows.changes_to(message)?.into_iter();
        for held in changes.chain(self.rows.get(message)?) {
            self.rows.delete(&held.fact)?;
        }
        self.rows.put(&Held {
            fact: HistoryFact::Deletion(deletion),
            origin,
            outbox: false,
        })
    }

    /// A better source has `told` as `better`. What the teller said about it
    /// goes. What others changed live was matched to `told`, so it stays only if
    /// that was the same message of the same chat.
    pub(super) fn replace_told(
        &mut self,
        told: &Held,
        better: &HistoryFact,
    ) -> Result<(), HistoryError> {
        let is_same = match (&told.fact, better) {
            (HistoryFact::Message(told), HistoryFact::Message(better)) => {
                told.mine == better.mine
                    && told.group_person == better.group_person
                    && is_same_chat(&self.rows, &told.conversation, &better.conversation)?
            }
            _ => false,
        };
        for held in self.rows.changes_to(better.id())? {
            if !held.origin.is_word() {
                continue;
            }
            self.rows.delete(&held.fact)?;
            if is_same && held.origin != told.origin {
                self.rows.put(&Held {
                    fact: held.fact,
                    origin: HistoryOrigin::ThisDevice,
                    outbox: true,
                })?;
            }
        }
        Ok(())
    }
}

/// Everyone in `contacts` whom this device or the person's store wrote down.
pub(super) fn known_people(contacts: &[Held], people: &People) -> BTreeSet<PersonId> {
    let known = contacts.iter().filter(|held| !held.origin.is_word());
    known
        .filter_map(|held| match &held.fact {
            HistoryFact::Contact(contact) => Some(people.person(contact.person)),
            _ => None,
        })
        .collect()
}

fn with_stated_time(mut fact: HistoryFact, now_ms: i64) -> Option<HistoryFact> {
    match &mut fact {
        HistoryFact::Message(message) => {
            message.recorded_at_ms = stated(message.recorded_at_ms, now_ms)?;
        }
        HistoryFact::Edit(edit) => edit.recorded_at_ms = stated(edit.recorded_at_ms, now_ms)?,
        HistoryFact::Reaction(reaction) => {
            reaction.recorded_at_ms = stated(reaction.recorded_at_ms, now_ms)?;
        }
        HistoryFact::ReadUpTo { at_ms, .. } => *at_ms = stated(*at_ms, now_ms)?,
        HistoryFact::GroupName { updated_at_ms, .. } => {
            *updated_at_ms = stated(*updated_at_ms, now_ms)?;
        }
        HistoryFact::Contact(contact) => {
            *contact = ContactFact {
                updated_at_ms: stated(contact.updated_at_ms, now_ms)?,
                // It would move a chat this device has to another person.
                joined: false,
                ..contact.clone()
            };
        }
        HistoryFact::Deletion(_)
        | HistoryFact::Media(_)
        | HistoryFact::Removed(_)
        | HistoryFact::HistoryDeleted { .. } => {}
    }
    Some(fact)
}
