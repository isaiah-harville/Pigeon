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

use super::fact::{may_change, ContactFact, Conversation, FactId, HistoryFact};
use super::handover::{WireBundle, FORMAT};
use super::key::{EntryKeys, HistoryKey};
use super::merge::{Applied, Merge};
use super::people::{is_ephemeral, People};
use super::rows::Rows;
use super::seal::EntryName;
use super::{History, HistoryError, HistoryOrigin};

/// What a new device accepts as one bundle.
pub(crate) const MAX_BUNDLE_BYTES: u64 = 8 * 1024 * 1024;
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
                opened += u64::from(matches!(fact, HistoryFact::Message(_)));
                merge.take_from_device(fact, from, now_ms)?;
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

impl Merge<'_> {
    fn take_from_device(
        &mut self,
        fact: HistoryFact,
        from: MemberId,
        now_ms: i64,
    ) -> Result<Applied, HistoryError> {
        let Some(fact) = with_stated_time(fact, now_ms) else {
            return Ok(Applied::Refused);
        };
        let origin = HistoryOrigin::Device(from);
        let is_ephemeral =
            |merge: &Self, chat: &Conversation| is_ephemeral(&merge.rows, merge.state, chat);
        match &fact {
            HistoryFact::Message(message) => {
                let is_deleted = self.state.deleted_up_to_ms >= Some(message.recorded_at_ms);
                if is_deleted || is_ephemeral(self, &message.conversation)? {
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
                if is_ephemeral(self, conversation)? {
                    return Ok(Applied::Dead);
                }
            }
            HistoryFact::GroupName { .. } => {}
            HistoryFact::Contact(contact) => {
                if contact.writer != from || self.knows(contact.person)? {
                    return Ok(Applied::Refused);
                }
            }
            HistoryFact::Media(_)
            | HistoryFact::Removed(_)
            | HistoryFact::HistoryDeleted { .. } => return Ok(Applied::Refused),
        }
        self.apply(fact, origin)
    }

    /// Whether the message that `change` is about is here only because `device`
    /// said so.
    fn is_word_of(&self, device: MemberId, change: &HistoryFact) -> Result<bool, HistoryError> {
        let target = change.target().map(|target| target.fact_id());
        let held = target.map(|id| self.rows.get(id)).transpose()?.flatten();
        Ok(held.is_some_and(|held| held.origin == HistoryOrigin::Device(device)))
    }

    fn knows(&self, person: PersonId) -> Result<bool, HistoryError> {
        let person = People::load(&self.rows)?.person(person);
        Ok(known_people(&self.rows)?.contains(&person))
    }

    /// Drops a message that a device handed over, on that device's word. It stays
    /// if this device has a change to it from elsewhere.
    fn drop_handed_over(&mut self, message: FactId) -> Result<Applied, HistoryError> {
        let changes = self.rows.changes_to(message)?;
        if !changes
            .iter()
            .all(|held| matches!(held.origin, HistoryOrigin::Device(_)))
        {
            return Ok(Applied::Refused);
        }
        for held in changes.into_iter().chain(self.rows.get(message)?) {
            self.rows.delete(&held.fact)?;
        }
        Ok(Applied::Kept)
    }

    /// Drops what other devices said about a message, now that a better source
    /// has it.
    pub(super) fn drop_changes_handed_over(&mut self, message: FactId) -> Result<(), HistoryError> {
        for held in self.rows.changes_to(message)? {
            if matches!(held.origin, HistoryOrigin::Device(_)) {
                self.rows.delete(&held.fact)?;
            }
        }
        Ok(())
    }
}

/// Everyone this device or the person's store has a contact entry for.
pub(super) fn known_people(rows: &Rows<'_>) -> Result<BTreeSet<PersonId>, HistoryError> {
    let people = People::load(rows)?;
    let contacts = rows.contacts()?.into_iter();
    Ok(contacts
        .filter_map(|held| match (held.origin, held.fact) {
            (HistoryOrigin::Device(_), _) => None,
            (_, HistoryFact::Contact(contact)) => Some(people.person(contact.person)),
            _ => None,
        })
        .collect())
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
