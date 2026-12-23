// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Reading history. Entries are opened a day at a time, newest first, so the
//! end of a long chat costs no more than the end of a short one.

use std::collections::BTreeMap;

use pigeon_core::{MemberId, PersonId};

use super::fact::{ContactFact, Content, Conversation, FactId, HistoryFact, MessageRef, Reply};
use super::late::is_too_late;
use super::people::People;
use super::rows::{DAY_MS, Held, Rows, better_sourced, message_of};
use super::takeover::known_people;
use super::{History, HistoryError};
use crate::attachment::Attachment;
use crate::change::MAX_KEPT_EDIT_VERSIONS;
use crate::event::LinkPreview;

/// Messages one [`History::search`] call opens before it returns what it has,
/// so a call never holds the client for long.
const SEARCH_BATCH: usize = 20_000;

/// Where this device got a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryOrigin {
    /// It was sent or received here.
    ThisDevice,
    /// It was in the history store, put there by another of the person's
    /// devices.
    Store,
    /// Another device handed it over.
    Device(MemberId),
}

impl HistoryOrigin {
    /// Whether only another device vouches for it. Everything else goes before
    /// that.
    pub(super) fn is_word(&self) -> bool {
        matches!(self, Self::Device(_))
    }
}

/// One message as a host shows it. It holds plaintext and implements no
/// serialization trait: keep it in memory.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryMessage {
    pub message: MessageRef,
    pub conversation: Conversation,
    /// Whether this person sent it.
    pub mine: bool,
    /// When the first of the person's devices sent or received it.
    pub recorded_at_ms: i64,
    /// What the sender says. 0 when they did not, as in groups.
    pub sent_at_ms: i64,
    pub body: HistoryBody,
    /// The current reaction of each device that has one.
    pub reactions: Vec<Reaction>,
    pub origin: HistoryOrigin,
}

#[derive(Clone, PartialEq, Eq)]
pub enum HistoryBody {
    Text {
        text: String,
        /// What it said before each edit, oldest first, at most
        /// [`MAX_KEPT_EDIT_VERSIONS`].
        earlier: Vec<String>,
        reply: Option<Reply>,
        link_preview: Option<LinkPreview>,
        /// Which attachment holds the preview's image.
        preview_image: Option<u32>,
        attachments: Vec<Attachment>,
    },
    /// The sender deleted it for everyone.
    Deleted,
    /// The sender took a screenshot of the chat.
    Screenshot,
    RelaysShared(Vec<String>),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Reaction {
    /// The device that sent it.
    pub from: MemberId,
    /// Whether that is one of this person's own devices.
    pub mine: bool,
    pub emoji: String,
}

/// Prints no content.
impl std::fmt::Debug for HistoryMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryMessage")
            .field("id", &self.message.id())
            .field("mine", &self.mine)
            .field("recorded_at_ms", &self.recorded_at_ms)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

impl HistoryMessage {
    pub fn position(&self) -> Position {
        Position {
            at_ms: self.recorded_at_ms,
            id: self.message.fact_id(),
        }
    }
}

/// A place in a chat, for reading the messages before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    at_ms: i64,
    id: FactId,
}

impl Position {
    /// For a host that keeps its place as bytes.
    pub fn to_bytes(self) -> Vec<u8> {
        [self.at_ms.to_be_bytes().as_slice(), &self.id.0].concat()
    }

    /// Reads back [`Position::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (at_ms, id) = bytes.split_first_chunk()?;
        Some(Self {
            at_ms: i64::from_be_bytes(*at_ms),
            id: FactId(id.try_into().ok()?),
        })
    }

    fn start_of(day: i32) -> Self {
        Self {
            at_ms: i64::from(day) * DAY_MS,
            id: FactId([0; 16]),
        }
    }
}

/// What one search call found, newest first.
#[derive(Clone, Debug)]
pub struct SearchPage {
    pub messages: Vec<HistoryMessage>,
    /// Pass it back to search older messages. `None` once all were searched.
    pub next: Option<Position>,
}

/// Someone this person talked to, as their devices knew them.
#[derive(Clone, PartialEq, Eq)]
pub struct HistoryContact {
    pub person: PersonId,
    pub name: String,
    /// An encoded contact card, or empty for someone who is only blocked.
    pub card: Vec<u8>,
    pub blocked: bool,
    /// The directory and account that vouched for them. History never says
    /// that someone was verified in person: that stays with the device.
    pub vouched: Option<(String, String)>,
}

impl History {
    /// The newest `limit` messages of a chat, or the newest before `before`,
    /// oldest first.
    pub fn messages(
        &self,
        conversation: &Conversation,
        before: Option<Position>,
        limit: usize,
    ) -> Result<Vec<HistoryMessage>, HistoryError> {
        let rows = self.rows();
        let people = People::load(&rows)?;
        let mut days: BTreeMap<i32, Vec<Conversation>> = BTreeMap::new();
        for chat in people.filed_under(conversation) {
            for day in rows.days(&chat)? {
                days.entry(day).or_default().push(chat);
            }
        }
        let mut found = Vec::new();
        for (day, chats) in days.into_iter().rev() {
            if found.len() >= limit {
                break;
            }
            if before.is_some_and(|before| Position::start_of(day) >= before) {
                continue;
            }
            let mut held = Vec::new();
            for chat in chats {
                held.extend(rows.on_day(&chat, day)?);
            }
            let mut held = positioned(held, before);
            held.truncate(limit - found.len());
            for (_, held) in held {
                found.extend(show(&rows, &people, held)?);
            }
        }
        found.reverse();
        Ok(found)
    }

    /// One message, or `None` when history does not hold it.
    pub fn message(&self, message: &MessageRef) -> Result<Option<HistoryMessage>, HistoryError> {
        let rows = self.rows();
        let id = message.fact_id();
        let held = match rows.get(id)? {
            Some(held) => Some(held),
            None => rows.get(FactId::deletion_of(id))?,
        };
        held.map_or(Ok(None), |held| show(&rows, &People::load(&rows)?, held))
    }

    /// Every chat with something to show, the one with the newest message
    /// first.
    pub fn conversations(&self) -> Result<Vec<Conversation>, HistoryError> {
        let rows = self.rows();
        let people = People::load(&rows)?;
        let mut newest_in: BTreeMap<Conversation, Option<i64>> = BTreeMap::new();
        for (conversation, days) in rows.chats()? {
            let Some(last) = days.last() else { continue };
            let newest = rows
                .on_day(&conversation, *last)?
                .iter()
                .filter_map(|held| held.fact.place())
                .map(|place| place.at_ms)
                .max();
            let known = newest_in.entry(people.chat(conversation)).or_default();
            *known = newest.max(*known);
        }
        let mut chats: Vec<_> = newest_in
            .into_iter()
            .map(|(chat, newest)| (newest, chat))
            .collect();
        chats.sort_unstable_by(|a, b| b.cmp(a));
        Ok(chats.into_iter().map(|(_, chat)| chat).collect())
    }

    /// Messages whose text or attachment names contain `query`, without regard
    /// to case, newest first, in one chat or in all. A call opens a bounded
    /// number of messages, so it can find none and still have more to search.
    pub fn search(
        &self,
        query: &str,
        conversation: Option<&Conversation>,
        before: Option<Position>,
        limit: usize,
    ) -> Result<SearchPage, HistoryError> {
        let query = query.trim().to_lowercase();
        let mut page = SearchPage {
            messages: Vec::new(),
            next: None,
        };
        if query.is_empty() || limit == 0 {
            return Ok(page);
        }
        let rows = self.rows();
        let people = People::load(&rows)?;
        let only = conversation.map(|chat| people.filed_under(chat));
        let mut days: Vec<(i32, Conversation)> = Vec::new();
        for (chat, on) in rows.chats()? {
            if only.as_ref().is_none_or(|only| only.contains(&chat)) {
                days.extend(on.into_iter().map(|day| (day, chat)));
            }
        }
        days.sort_unstable_by(|a, b| b.cmp(a));
        let mut searched = 0;
        for same_day in days.chunk_by(|a, b| a.0 == b.0) {
            let day = same_day[0].0;
            if before.is_some_and(|before| Position::start_of(day) >= before) {
                continue;
            }
            if searched >= SEARCH_BATCH {
                page.next = Some(Position::start_of(day + 1));
                return Ok(page);
            }
            let mut held = Vec::new();
            for (day, chat) in same_day {
                held.extend(rows.on_day(chat, *day)?);
            }
            searched += held.len();
            for (position, held) in positioned(held, before) {
                let Some(message) = show(&rows, &people, held)? else {
                    continue;
                };
                if !matches(&message, &query) {
                    continue;
                }
                page.messages.push(message);
                if page.messages.len() == limit {
                    page.next = Some(position);
                    return Ok(page);
                }
            }
        }
        Ok(page)
    }

    /// The time up to which this person has read the chat, on any device.
    pub fn read_up_to_ms(&self, conversation: &Conversation) -> Result<Option<i64>, HistoryError> {
        let rows = self.rows();
        let mut marks = Vec::new();
        for chat in People::load(&rows)?.filed_under(conversation) {
            marks.extend(rows.get(FactId::read_up_to(&chat))?);
        }
        let marks = better_sourced(marks).into_iter();
        Ok(marks
            .filter_map(|held| match held.fact {
                HistoryFact::ReadUpTo { at_ms, .. } => Some(at_ms),
                _ => None,
            })
            .max())
    }

    /// The last name history knows for a group, also one this person left.
    pub fn group_name(&self, group: &[u8; 32]) -> Result<Option<String>, HistoryError> {
        Ok(
            match self
                .rows()
                .get(FactId::group_name(group))?
                .map(|held| held.fact)
            {
                Some(HistoryFact::GroupName { name, .. }) => Some(name),
                _ => None,
            },
        )
    }

    /// Everyone the person's devices wrote down, each as the device that
    /// changed them last knew them. It adds no contact and blocks nobody on
    /// this device; the host decides.
    pub fn contacts(&self) -> Result<Vec<HistoryContact>, HistoryError> {
        let rows = self.rows();
        let people = People::load(&rows)?;
        let contacts = rows.contacts()?;
        let known = known_people(&contacts, &people);
        let mut written: Vec<_> = contacts
            .into_iter()
            .filter_map(|held| match held.fact {
                HistoryFact::Contact(contact) => {
                    let is_known = known.contains(&people.person(contact.person));
                    (!held.origin.is_word() || !is_known).then_some(contact)
                }
                _ => None,
            })
            .collect();
        written.sort_unstable_by_key(|contact| (contact.updated_at_ms, contact.writer));
        let mut newest: BTreeMap<_, ContactFact> = BTreeMap::new();
        for mut contact in written {
            let person = people.person(contact.person);
            if let Some(older) = newest.remove(&person).filter(|_| !contact.blocked) {
                if contact.card.is_empty() {
                    contact.card = older.card;
                }
                contact.vouched = contact.vouched.or(older.vouched);
            }
            newest.insert(person, contact);
        }
        Ok(newest
            .into_iter()
            .map(|(person, contact)| HistoryContact {
                person,
                name: contact.name,
                card: contact.card,
                blocked: contact.blocked,
                vouched: contact.vouched,
            })
            .collect())
    }
}

/// The message as it now stands, with every edit and reaction applied.
fn show(
    rows: &Rows<'_>,
    people: &People,
    held: Held,
) -> Result<Option<HistoryMessage>, HistoryError> {
    let origin = held.origin;
    let message = match held.fact {
        HistoryFact::Message(message) => message,
        HistoryFact::Deletion(deletion) => {
            let Some(place) = deletion.place else {
                return Ok(None);
            };
            return Ok(Some(HistoryMessage {
                mine: deletion.mine,
                message: deletion.target,
                conversation: people.chat(place.conversation),
                recorded_at_ms: place.at_ms,
                sent_at_ms: 0,
                body: HistoryBody::Deleted,
                reactions: Vec::new(),
                origin,
            }));
        }
        _ => return Ok(None),
    };
    let mut edits = Vec::new();
    let mut reactions = Vec::new();
    for change in rows.changes_to(message.reference.fact_id())? {
        let id = change.fact.id();
        if is_too_late(&change.fact, &message) {
            continue;
        }
        match change.fact {
            HistoryFact::Edit(edit) => edits.push((edit.recorded_at_ms, id, edit.text)),
            HistoryFact::Reaction(reaction) => reactions.push((
                reaction.recorded_at_ms,
                id,
                reaction.from,
                reaction.mine,
                reaction.emoji,
            )),
            _ => {}
        }
    }
    let body = match message.content {
        Content::Text {
            text,
            reply,
            link_preview,
            preview_image,
            attachments,
        } => {
            edits.sort_unstable();
            let mut earlier = vec![text];
            earlier.extend(edits.into_iter().map(|(_, _, text)| text));
            let text = earlier.pop().unwrap_or_default();
            let extra = earlier.len().saturating_sub(MAX_KEPT_EDIT_VERSIONS);
            earlier.drain(..extra);
            HistoryBody::Text {
                text,
                earlier,
                reply,
                link_preview,
                preview_image,
                attachments,
            }
        }
        Content::Screenshot => HistoryBody::Screenshot,
        Content::RelaysShared(urls) => HistoryBody::RelaysShared(urls),
    };
    reactions.sort_unstable();
    let mut current = BTreeMap::new();
    let is_direct = matches!(message.conversation, Conversation::Direct(_));
    for (_, _, from, mine, emoji) in reactions {
        let device = (!is_direct).then_some(from);
        current.insert((device, mine), (from, emoji));
    }
    Ok(Some(HistoryMessage {
        mine: message.mine,
        message: message.reference,
        conversation: people.chat(message.conversation),
        recorded_at_ms: message.recorded_at_ms,
        sent_at_ms: message.sent_at_ms,
        body,
        reactions: current
            .into_iter()
            .filter_map(|((_, mine), (from, emoji))| {
                let emoji = emoji?;
                Some(Reaction { from, mine, emoji })
            })
            .collect(),
        origin,
    }))
}

/// The rows before `before`, newest first.
fn positioned(held: Vec<Held>, before: Option<Position>) -> Vec<(Position, Held)> {
    let mut placed: Vec<_> = held
        .into_iter()
        .filter_map(|held| {
            let position = Position {
                at_ms: held.fact.place()?.at_ms,
                id: message_of(&held),
            };
            before
                .is_none_or(|before| position < before)
                .then_some((position, held))
        })
        .collect();
    placed.sort_unstable_by_key(|(position, _)| std::cmp::Reverse(*position));
    placed
}

fn matches(message: &HistoryMessage, query: &str) -> bool {
    let HistoryBody::Text {
        text, attachments, ..
    } = &message.body
    else {
        return false;
    };
    text.to_lowercase().contains(query)
        || attachments.iter().any(|attachment| {
            attachment
                .file_name()
                .is_some_and(|name| name.to_lowercase().contains(query))
        })
}
