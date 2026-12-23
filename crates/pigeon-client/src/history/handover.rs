// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Handing history to a new device of the same person, a bundle at a time, and
//! taking it in there (`docs/design/multi-device-history.md`, "Approval on an
//! older device").
//!
//! The new device has no proof that the older one tells the truth, so nothing
//! in a bundle changes, deletes, or hides what it received itself.

use std::collections::HashMap;

use pigeon_core::MemberId;
use prost::Message;
use serde::{Deserialize, Serialize};

use super::fact::{may_change, ContactFact, Conversation, FactId, HistoryFact};
use super::key::{EntryKeys, HistoryKey};
use super::merge::{Applied, Merge};
use super::people::{is_ephemeral, People};
use super::rows::{day_of, Held, Rows};
use super::seal::EntryName;
use super::state::State;
use super::{History, HistoryError, HistoryOrigin};

/// Entries one bundle holds before it is closed. A relay blob is 1 MiB.
const BUNDLE_BYTES: usize = 900 * 1024;
/// The most one message takes with everything that changed it. Changes past
/// that stay behind.
const MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// What a new device accepts as one bundle.
pub(crate) const MAX_BUNDLE_BYTES: u64 = 8 * 1024 * 1024;
/// SQLite gives a row that replaces the newest one its number again, so the
/// last few before a mark are read once more.
const ROWS_READ_AGAIN: i64 = 64;
const FORMAT: u32 = 1;
const ROWS_PER_READ: usize = 100;

#[derive(Clone, PartialEq, Message)]
struct WireBundle {
    /// [`FORMAT`]. It also keeps a bundle from being empty.
    #[prost(uint32, tag = "2")]
    format: u32,
    /// Messages that no earlier bundle held.
    #[prost(uint64, tag = "3")]
    messages: u64,
    #[prost(message, repeated, tag = "1")]
    entries: Vec<WireEntry>,
}

/// A [`SealedEntry`](super::SealedEntry). Its key is the one that came with the
/// bundle.
#[derive(Clone, PartialEq, Message)]
struct WireEntry {
    #[prost(bytes = "vec", tag = "1")]
    name: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    bytes: Vec<u8>,
}

/// Where a handover goes on. It names a place in the history and not a count, so
/// messages that are deleted meanwhile shift nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Cursor {
    /// Contacts, group names, and read marks, after the one with this id.
    Registers(Option<[u8; 16]>),
    /// Messages, newest first, before the one recorded then with this id.
    Messages(Option<(i64, [u8; 16])>),
    /// What was written since the approval, after this row.
    Since(i64),
}

pub(crate) struct Bundle {
    pub(crate) bytes: Vec<u8>,
    pub(crate) next: Cursor,
    pub(crate) messages: u64,
    /// Nothing is left to hand over now.
    pub(crate) is_last: bool,
}

struct Packer {
    keys: EntryKeys,
    bundle: WireBundle,
    size: usize,
}

impl Packer {
    /// Adds the facts together, or returns `false` when they belong in the next
    /// bundle.
    /// `is_new` is `false` for what an earlier bundle may have held.
    fn add(&mut self, facts: &[HistoryFact], is_new: bool) -> Result<bool, HistoryError> {
        let mut entries = Vec::with_capacity(facts.len());
        let mut size = 0;
        for fact in facts {
            let sealed = self.keys.seal(fact.id(), &fact.encode())?;
            let entry = WireEntry {
                name: sealed.name.0.to_vec(),
                bytes: sealed.bytes,
            };
            size += entry.encoded_len() + 4;
            if size > MESSAGE_BYTES {
                break;
            }
            entries.push(entry);
        }
        if self.size > 0 && self.size + size > BUNDLE_BYTES {
            return Ok(false);
        }
        self.size += size;
        self.bundle.messages += facts
            .iter()
            .filter(|fact| is_new && matches!(fact, HistoryFact::Message(_)))
            .count() as u64;
        self.bundle.entries.append(&mut entries);
        Ok(true)
    }
}

/// Reads what may be handed over: nothing of an ephemeral chat, and each chat
/// under the name it goes by now, which the new device cannot work out.
struct Reader<'a> {
    rows: Rows<'a>,
    state: State,
    people: People,
    writer: MemberId,
    ephemeral: HashMap<Conversation, bool>,
}

impl Reader<'_> {
    fn is_kept(&mut self, chat: &Conversation) -> Result<bool, HistoryError> {
        if let Some(ephemeral) = self.ephemeral.get(chat) {
            return Ok(!ephemeral);
        }
        let ephemeral = is_ephemeral(&self.rows, &self.state, chat)?;
        self.ephemeral.insert(*chat, ephemeral);
        Ok(!ephemeral)
    }

    fn registers(&mut self) -> Result<Vec<HistoryFact>, HistoryError> {
        let mut facts: Vec<_> = self
            .rows
            .contacts()?
            .into_iter()
            .map(|held| held.fact)
            .filter(|fact| self.is_own_contact(fact))
            .collect();
        for (chat, _) in self.rows.chats()? {
            if !self.is_kept(&chat)? {
                continue;
            }
            let mut ids = vec![FactId::read_up_to(&chat)];
            if let Conversation::Group(group) = &chat {
                ids.push(FactId::group_name(group));
            }
            for id in ids {
                facts.extend(self.rows.get(id)?.map(|held| self.renamed(held.fact)));
            }
        }
        facts.sort_unstable_by_key(HistoryFact::id);
        Ok(facts)
    }

    fn is_own_contact(&self, fact: &HistoryFact) -> bool {
        matches!(fact, HistoryFact::Contact(contact) if contact.writer == self.writer)
    }

    /// The newest message before `before`, with the day it is on.
    fn messages_of_day(
        &mut self,
        day: i32,
        before: Option<(i64, FactId)>,
    ) -> Result<Vec<Held>, HistoryError> {
        let mut found = Vec::new();
        for (chat, days) in self.rows.chats()? {
            if days.binary_search(&day).is_err() || !self.is_kept(&chat)? {
                continue;
            }
            found.extend(self.rows.on_day(&chat, day)?);
        }
        found.retain(|held| {
            matches!(held.fact, HistoryFact::Message(_))
                && before.is_none_or(|before| order(&held.fact) < before)
        });
        found.sort_unstable_by_key(|held| std::cmp::Reverse(order(&held.fact)));
        Ok(found)
    }

    /// The message and all that changed it, in the order the new device takes
    /// them.
    fn with_changes(&self, message: HistoryFact) -> Result<Vec<HistoryFact>, HistoryError> {
        let changes = self.rows.changes_to(message.id())?;
        let mut facts = vec![self.renamed(message)];
        facts.extend(
            changes
                .into_iter()
                .map(|held| held.fact)
                .filter(|fact| matches!(fact, HistoryFact::Edit(_) | HistoryFact::Reaction(_))),
        );
        Ok(facts)
    }

    /// What to hand over for a row written since the approval.
    fn since(&mut self, held: Held) -> Result<Vec<HistoryFact>, HistoryError> {
        let chat = match &held.fact {
            HistoryFact::Message(message) => message.conversation,
            HistoryFact::Edit(_) | HistoryFact::Reaction(_) => {
                let target = held.fact.target().map(|target| target.fact_id());
                let message = target.map(|id| self.rows.get(id)).transpose()?.flatten();
                match message.and_then(|held| held.fact.place()) {
                    Some(place) => place.conversation,
                    None => return Ok(Vec::new()),
                }
            }
            HistoryFact::Deletion(deletion) => match deletion.place {
                Some(place) => place.conversation,
                None => return Ok(vec![held.fact]),
            },
            HistoryFact::ReadUpTo { conversation, .. } => *conversation,
            HistoryFact::GroupName { group, .. } => Conversation::Group(*group),
            HistoryFact::Contact(_) if self.is_own_contact(&held.fact) => {
                return Ok(vec![held.fact])
            }
            HistoryFact::Contact(_)
            | HistoryFact::Media(_)
            | HistoryFact::Removed(_)
            | HistoryFact::HistoryDeleted { .. } => return Ok(Vec::new()),
        };
        if !self.is_kept(&chat)? {
            return Ok(Vec::new());
        }
        match held.fact {
            message @ HistoryFact::Message(_) => self.with_changes(message),
            fact => Ok(vec![self.renamed(fact)]),
        }
    }

    fn renamed(&self, mut fact: HistoryFact) -> HistoryFact {
        match &mut fact {
            HistoryFact::Message(message) => {
                message.conversation = self.people.chat(message.conversation);
            }
            HistoryFact::ReadUpTo { conversation, .. } => {
                *conversation = self.people.chat(*conversation);
            }
            _ => {}
        }
        fact
    }
}

fn order(fact: &HistoryFact) -> (i64, FactId) {
    let at_ms = fact.place().map_or(i64::MIN, |place| place.at_ms);
    (at_ms, fact.id())
}

impl History {
    /// The newest row, for [`Cursor::Since`] once every message was handed over.
    pub(crate) fn newest_row(&self) -> Result<i64, HistoryError> {
        let newest: Option<i64> =
            self.db
                .query_row("SELECT MAX(rowid) FROM entries", [], |row| row.get(0))?;
        Ok(newest.unwrap_or(0))
    }

    /// The next bundle for a new device, sealed under `key`. `since` is
    /// [`History::newest_row`] when the user approved, and `writer` this device.
    pub(crate) fn hand_over(
        &self,
        key: &HistoryKey,
        writer: &MemberId,
        from: Cursor,
        since: i64,
    ) -> Result<Bundle, HistoryError> {
        let rows = self.rows();
        let mut reader = Reader {
            state: rows.state()?,
            people: People::load(&rows)?,
            rows,
            writer: *writer,
            ephemeral: HashMap::new(),
        };
        let mut packer = Packer {
            keys: EntryKeys::of(key),
            bundle: WireBundle {
                format: FORMAT,
                messages: 0,
                entries: Vec::new(),
            },
            size: 0,
        };
        let (next, is_last) = fill(&mut reader, &mut packer, from, since)?;
        Ok(Bundle {
            messages: packer.bundle.messages,
            bytes: packer.bundle.encode_to_vec(),
            next,
            is_last,
        })
    }

    /// Takes in a bundle from the older device `from`. Returns how many messages
    /// it held, or `None` for one that no client writes. Taking it in again
    /// changes nothing.
    pub(crate) fn take_over(
        &mut self,
        bytes: &[u8],
        key: &HistoryKey,
        from: MemberId,
        now_ms: i64,
    ) -> Result<Option<u64>, HistoryError> {
        let bundle = match WireBundle::decode(bytes) {
            Ok(bundle) if bundle.format == FORMAT => bundle,
            _ => return Ok(None),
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

/// Packs what fits, and returns where to go on and whether nothing is left.
fn fill(
    reader: &mut Reader<'_>,
    packer: &mut Packer,
    from: Cursor,
    since: i64,
) -> Result<(Cursor, bool), HistoryError> {
    let mut cursor = from;
    loop {
        cursor = match cursor {
            Cursor::Registers(after) => {
                let mut last = after;
                for fact in reader.registers()? {
                    if after.is_some_and(|after| fact.id().0 <= after) {
                        continue;
                    }
                    if !packer.add(std::slice::from_ref(&fact), true)? {
                        return Ok((Cursor::Registers(last), false));
                    }
                    last = Some(fact.id().0);
                }
                Cursor::Messages(None)
            }
            Cursor::Messages(before) => {
                let mut last = before;
                let mut days: Vec<i32> = reader
                    .rows
                    .chats()?
                    .into_iter()
                    .flat_map(|(_, days)| days)
                    .filter(|day| before.is_none_or(|(at_ms, _)| *day <= day_of(at_ms)))
                    .collect();
                days.sort_unstable_by(|a, b| b.cmp(a));
                days.dedup();
                for day in days {
                    let before = last.map(|(at_ms, id)| (at_ms, FactId(id)));
                    for held in reader.messages_of_day(day, before)? {
                        let (at_ms, id) = order(&held.fact);
                        let facts = reader.with_changes(held.fact)?;
                        if !packer.add(&facts, true)? {
                            return Ok((Cursor::Messages(last), false));
                        }
                        last = Some((at_ms, id.0));
                    }
                }
                Cursor::Since(since - ROWS_READ_AGAIN)
            }
            Cursor::Since(after) => {
                let rows = reader.rows.written_after(after, ROWS_PER_READ)?;
                let Some(mut last) = rows.last().map(|(row, _)| *row) else {
                    return Ok((cursor, true));
                };
                let mut done = after;
                for (row, held) in rows {
                    let facts = held.map(|held| reader.since(held)).transpose()?;
                    let facts = facts.unwrap_or_default();
                    if !facts.is_empty() && !packer.add(&facts, row > since)? {
                        last = done;
                        return Ok((Cursor::Since(last), false));
                    }
                    done = row;
                }
                Cursor::Since(last)
            }
        };
    }
}

impl Merge<'_> {
    /// Applies a fact another device handed over. What this device got from the
    /// sender, or from the person's own store, stays as it is.
    fn take_from_device(
        &mut self,
        fact: HistoryFact,
        from: MemberId,
        now_ms: i64,
    ) -> Result<Applied, HistoryError> {
        let origin = HistoryOrigin::Device(from);
        let is_ephemeral =
            |merge: &Self, chat: &Conversation| is_ephemeral(&merge.rows, merge.state, chat);
        match fact {
            HistoryFact::Message(mut message) => {
                message.recorded_at_ms = message.recorded_at_ms.min(now_ms);
                let is_deleted = self.state.deleted_up_to_ms >= Some(message.recorded_at_ms);
                if is_deleted || is_ephemeral(self, &message.conversation)? {
                    return Ok(Applied::Dead);
                }
                self.apply(HistoryFact::Message(message), origin)
            }
            HistoryFact::Edit(_) | HistoryFact::Reaction(_) => {
                if !self.was_handed_over(&fact)? {
                    return Ok(Applied::Refused);
                }
                self.apply(fact, origin)
            }
            HistoryFact::Deletion(deletion) => {
                let is_senders = may_change(&deletion.from, deletion.target.sender());
                let target = deletion.target.fact_id();
                if !is_senders || !self.was_handed_over(&HistoryFact::Deletion(deletion))? {
                    return Ok(Applied::Refused);
                }
                self.purge(target, false)?;
                Ok(Applied::Kept)
            }
            HistoryFact::ReadUpTo {
                conversation,
                at_ms,
            } => {
                if is_ephemeral(self, &conversation)? {
                    return Ok(Applied::Dead);
                }
                let at_ms = at_ms.min(now_ms);
                self.apply(
                    HistoryFact::ReadUpTo {
                        conversation,
                        at_ms,
                    },
                    origin,
                )
            }
            HistoryFact::GroupName { .. } => self.apply(fact, origin),
            HistoryFact::Contact(contact) => {
                if contact.writer != from || self.knows_contact(&contact)? {
                    return Ok(Applied::Refused);
                }
                let contact = ContactFact {
                    updated_at_ms: contact.updated_at_ms.min(now_ms),
                    // It would move a chat this device has to another person.
                    joined: false,
                    ..contact
                };
                self.apply(HistoryFact::Contact(contact), origin)
            }
            HistoryFact::Media(_)
            | HistoryFact::Removed(_)
            | HistoryFact::HistoryDeleted { .. } => Ok(Applied::Refused),
        }
    }

    /// Whether the message that `change` is about is here only on the word of
    /// another device.
    fn was_handed_over(&self, change: &HistoryFact) -> Result<bool, HistoryError> {
        let target = change.target().map(|target| target.fact_id());
        let held = target.map(|id| self.rows.get(id)).transpose()?.flatten();
        Ok(held.is_some_and(|held| matches!(held.origin, HistoryOrigin::Device(_))))
    }

    fn knows_contact(&self, contact: &ContactFact) -> Result<bool, HistoryError> {
        Ok(self.rows.contacts()?.iter().any(|held| {
            held.origin == HistoryOrigin::ThisDevice
                && matches!(&held.fact, HistoryFact::Contact(known) if known.person == contact.person)
        }))
    }

    /// Drops what other devices said about a message, now that this one got it
    /// from its sender.
    pub(super) fn drop_changes_handed_over(&mut self, message: FactId) -> Result<(), HistoryError> {
        for held in self.rows.changes_to(message)? {
            if matches!(held.origin, HistoryOrigin::Device(_)) {
                self.rows.delete(&held.fact)?;
                self.queue(super::rows::Removal::Fact(held.fact.id()))?;
            }
        }
        Ok(())
    }
}
