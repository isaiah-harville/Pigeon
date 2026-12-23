// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Chats that turned out to be one. A chat is filed under the device the user
//! wrote with until that device proves whose it is. Its messages stay where
//! they are, and every reading takes the chats of one person together.

use std::collections::{BTreeMap, BTreeSet};

use pigeon_core::{AccountName, MemberId, PersonId};

use super::fact::{Conversation, HistoryFact};
use super::rows::Rows;
use super::state::State;
use super::HistoryError;

/// Which person each device of a contact belongs to.
#[derive(Default)]
pub(super) struct People(BTreeMap<MemberId, PersonId>);

impl People {
    pub(super) fn load(rows: &Rows<'_>) -> Result<Self, HistoryError> {
        let mut written: Vec<_> = rows
            .contacts()?
            .into_iter()
            .filter_map(|held| match held.fact {
                HistoryFact::Contact(contact) if contact.joined => Some(contact),
                _ => None,
            })
            .collect();
        written.sort_unstable_by_key(|contact| (contact.updated_at_ms, contact.writer));
        Ok(Self(
            written
                .into_iter()
                .filter_map(|contact| {
                    let PersonId::Device(device) = contact.person else {
                        return None;
                    };
                    let (directory, account) = contact.vouched?;
                    let account = AccountName::new(&directory, &account).ok()?;
                    Some((device, account.person_id()))
                })
                .collect(),
        ))
    }

    pub(super) fn person(&self, person: PersonId) -> PersonId {
        match person {
            PersonId::Device(device) => self.0.get(&device).copied().unwrap_or(person),
            PersonId::Account(_) => person,
        }
    }

    /// The name `chat` goes by.
    pub(super) fn chat(&self, chat: Conversation) -> Conversation {
        match chat {
            Conversation::Direct(person) => Conversation::Direct(self.person(person)),
            Conversation::Group(_) => chat,
        }
    }

    /// Everything the chat's messages are filed under.
    pub(super) fn filed_under(&self, chat: &Conversation) -> BTreeSet<Conversation> {
        let name = self.chat(*chat);
        let devices = self
            .0
            .iter()
            .filter(|(_, person)| Conversation::Direct(**person) == name)
            .map(|(device, _)| Conversation::Direct(PersonId::Device(*device)));
        devices.chain([name]).collect()
    }
}

/// Whether two names stand for one chat.
pub(super) fn is_same_chat(
    rows: &Rows<'_>,
    a: &Conversation,
    b: &Conversation,
) -> Result<bool, HistoryError> {
    if a == b {
        return Ok(true);
    }
    if !matches!((a, b), (Conversation::Direct(_), Conversation::Direct(_))) {
        return Ok(false);
    }
    let people = People::load(rows)?;
    Ok(people.chat(*a) == people.chat(*b))
}

/// Whether the chat is ephemeral under any of its names.
pub(super) fn is_ephemeral(
    rows: &Rows<'_>,
    state: &State,
    chat: &Conversation,
) -> Result<bool, HistoryError> {
    for ephemeral in &state.ephemeral {
        if is_same_chat(rows, ephemeral, chat)? {
            return Ok(true);
        }
    }
    Ok(false)
}
