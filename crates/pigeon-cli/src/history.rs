// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The terminal client's message history, sealed in its vault under its own
//! label. The client hands events over at least once; history records each
//! one, seals, and only then acknowledges it, deduplicating by message id.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use pigeon_client::attachment::Attachment;
use pigeon_client::client::{Client, now_ms};
use pigeon_client::event::{ContactRef, Event, EventBody};
use pigeon_client::vault::{Vault, VaultError};

use crate::Result;
use crate::display::notice;

const LABEL: &str = "history";
/// Where history lived before it moved out of `pigeon-client`, beside the
/// contact directory. Read only when `history` is missing.
const LEGACY_LABEL: &str = "app";
const MAX_PER_CONTACT: usize = 2_000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Delivery {
    Sent,
    Delivered,
    Read,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub mine: bool,
    pub text: String,
    pub at_ms: i64,
    #[serde(default)]
    pub delivery: Option<Delivery>,
    #[serde(default)]
    pub system: bool,
    /// Each pointer holds the key that opens its blobs, so it is kept only
    /// in this sealed history.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "sealed_pointers"
    )]
    pub attachments: Vec<Attachment>,
    /// Earlier texts of an edited message, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    /// A received message this user has displayed, so it needs no more read
    /// receipt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seen: bool,
}

impl HistoryEntry {
    pub fn message(id: String, mine: bool, text: String) -> Self {
        Self {
            id,
            mine,
            text,
            at_ms: now_ms(),
            delivery: None,
            system: false,
            attachments: Vec::new(),
            edits: Vec::new(),
            deleted: false,
            seen: false,
        }
    }

    pub fn with_attachments(self, attachments: Vec<Attachment>) -> Self {
        Self {
            attachments,
            ..self
        }
    }

    pub fn system(id: String, mine: bool, text: String) -> Self {
        Self {
            system: true,
            ..Self::message(id, mine, text)
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Sealed {
    #[serde(default)]
    history: BTreeMap<String, Vec<HistoryEntry>>,
    /// Member ids of the chats with read receipts turned off.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    receipts_off: BTreeSet<String>,
}

/// The history opened, but is not the JSON it should be. `serde_json`'s own
/// error can quote a message, so only its place is kept.
#[derive(Debug)]
pub struct UnreadableHistory {
    pub line: usize,
    pub column: usize,
}

impl UnreadableHistory {
    fn at(error: &serde_json::Error) -> Self {
        Self {
            line: error.line(),
            column: error.column(),
        }
    }
}

impl std::fmt::Display for UnreadableHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        VaultError::Corrupt("message history").fmt(f)
    }
}

impl std::error::Error for UnreadableHistory {}

pub struct History {
    vault: Arc<Vault>,
    sealed: Sealed,
    /// Holds a change no save has sealed yet, after a failed one.
    unsaved: bool,
}

impl History {
    pub fn open(vault: Arc<Vault>) -> Result<Self> {
        let bytes = match vault.load(LABEL)? {
            Some(bytes) => Some(bytes),
            None => vault.load(LEGACY_LABEL)?,
        };
        let sealed = match bytes {
            Some(bytes) => {
                serde_json::from_slice(&bytes).map_err(|error| UnreadableHistory::at(&error))?
            }
            None => Sealed::default(),
        };
        Ok(Self {
            vault,
            sealed,
            unsaved: false,
        })
    }

    pub fn of(&self, member_id: &str) -> &[HistoryEntry] {
        self.sealed
            .history
            .get(member_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Each entry with the number its first received attachment gets. Only
    /// received attachments are numbered, from 1, in history order, because
    /// fetching one this user sent would spend the recipient's read.
    pub fn numbered(&self, member_id: &str) -> impl Iterator<Item = (usize, &HistoryEntry)> {
        self.of(member_id).iter().scan(1, |next, entry| {
            let first = *next;
            if !entry.mine {
                *next += entry.attachments.len();
            }
            Some((first, entry))
        })
    }

    /// Received attachment `number`, as [`History::numbered`] counts them.
    pub fn received_attachment(&self, member_id: &str, number: usize) -> Option<&Attachment> {
        self.numbered(member_id)
            .filter(|(_, entry)| !entry.mine)
            .find_map(|(first, entry)| entry.attachments.get(number.checked_sub(first)?))
    }

    /// Adds something this user did and seals it.
    pub fn record(&mut self, member_id: &str, entry: HistoryEntry) -> Result<()> {
        self.push(member_id, entry);
        self.save()
    }

    /// Hands every pending event to `show` if it is new to history, seals
    /// history, and then acknowledges the event. Typing is shown and never
    /// recorded. A crash before the ack redelivers the event, and the
    /// duplicate changes nothing. An event whose save failed stays
    /// unacknowledged, and the next drain saves before it acknowledges it.
    pub fn drain(
        &mut self,
        client: &Mutex<Client>,
        mut show: impl FnMut(&EventBody, &History),
    ) -> Result<()> {
        loop {
            let Some(event) = client.lock().unwrap().next_event()? else {
                return Ok(());
            };
            if matches!(event.body, EventBody::Typing { .. }) {
                show(&event.body, self);
            } else if self.apply_event(&event) || self.unsaved {
                self.save()?;
                show(&event.body, self);
            }
            client.lock().unwrap().ack(&event.id)?;
        }
    }

    /// Records an event. Returns whether history changed.
    fn apply_event(&mut self, event: &Event) -> bool {
        match notice(&event.body) {
            Some((contact, text)) => {
                self.push_new(contact, HistoryEntry::system(event.id.clone(), false, text))
            }
            None => self.apply(&event.body),
        }
    }

    fn apply(&mut self, body: &EventBody) -> bool {
        match body {
            EventBody::Message {
                from,
                message_id,
                text,
                attachments,
                ..
            } => self.push_new(
                from,
                HistoryEntry::message(message_id.clone(), false, text.clone())
                    .with_attachments(attachments.clone()),
            ),
            EventBody::Sent { message_id } => self.mark_sent(message_id),
            EventBody::Delivered { to, message_id } => self.mark_delivered(to, message_id),
            EventBody::Accepted { by, acceptance_id } => self.push_new(
                by,
                HistoryEntry::system(
                    acceptance_id.clone(),
                    false,
                    "accepted your message request".into(),
                ),
            ),
            EventBody::MessageEdited {
                from,
                message_id,
                text,
                ..
            } => self.apply_edit(&from.member_id, message_id, text, now_ms()),
            EventBody::MessageDeleted {
                from, message_id, ..
            } => self.apply_delete(&from.member_id, message_id, now_ms()),
            EventBody::Read {
                by, message_ids, ..
            } => self.mark_read(&by.member_id, message_ids),
            EventBody::Typing { .. }
            | EventBody::Reaction { .. }
            | EventBody::ScreenshotNotice { .. }
            | EventBody::EphemeralChanged { .. }
            | EventBody::RelayRecommendation { .. }
            | EventBody::ContactRelaysChanged { .. }
            | EventBody::GroupMessageEdited { .. }
            | EventBody::GroupMessageDeleted { .. }
            | EventBody::GroupRead { .. }
            | EventBody::GroupTyping { .. }
            | EventBody::GroupCreated { .. }
            | EventBody::GroupMessage { .. }
            | EventBody::GroupDelivered { .. }
            | EventBody::GroupReaction { .. }
            | EventBody::GroupChanged { .. }
            | EventBody::GroupInviteeNotAdded { .. }
            | EventBody::GroupSecurityWarning { .. }
            | EventBody::Person(_) => false,
            EventBody::DirectoryKeyChanged {
                directory,
                account,
                previous,
                current,
            } => self.push_new(
                current,
                HistoryEntry::system(
                    format!("key-changed:{directory}:{account}:{}", previous.member_id),
                    false,
                    format!(
                        "was added because {directory} now gives {account} this key; \
                         the chat with {} is unchanged",
                        previous.name
                    ),
                ),
            ),
        }
    }

    fn push_new(&mut self, contact: &ContactRef, entry: HistoryEntry) -> bool {
        if self
            .of(&contact.member_id)
            .iter()
            .any(|seen| seen.id == entry.id)
        {
            return false;
        }
        self.push(&contact.member_id, entry);
        true
    }

    /// A relay stored one of this user's messages.
    fn mark_sent(&mut self, message_id: &str) -> bool {
        let entry = self
            .sealed
            .history
            .values_mut()
            .flatten()
            .find(|entry| entry.mine && !entry.system && entry.id == message_id);
        match entry {
            Some(entry) if entry.delivery.is_none() => {
                entry.delivery = Some(Delivery::Sent);
                true
            }
            _ => false,
        }
    }

    /// The contact's client recorded the entry with this id: a message, or
    /// the acceptance of their request.
    fn mark_delivered(&mut self, contact: &ContactRef, message_id: &str) -> bool {
        let entry = self
            .sealed
            .history
            .get_mut(&contact.member_id)
            .and_then(|history| history.iter_mut().find(|entry| entry.id == message_id));
        match entry {
            Some(entry) if entry.delivery < Some(Delivery::Delivered) => {
                entry.delivery = Some(Delivery::Delivered);
                true
            }
            _ => false,
        }
    }

    fn push(&mut self, member_id: &str, entry: HistoryEntry) {
        let history = self.sealed.history.entry(member_id.to_owned()).or_default();
        history.push(entry);
        if history.len() > MAX_PER_CONTACT {
            let excess = history.len() - MAX_PER_CONTACT;
            history.drain(..excess);
        }
    }

    fn save(&mut self) -> Result<()> {
        self.unsaved = true;
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&self.sealed).map_err(|_| VaultError::Corrupt("message history"))?,
        );
        self.vault.store(LABEL, &bytes)?;
        self.unsaved = false;
        Ok(())
    }
}

/// Pointers sealed as base64 of [`Attachment::to_bytes`], each checked
/// again on read.
mod sealed_pointers {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as B64;
    use pigeon_client::attachment::Attachment;
    use serde::de::Error as _;
    use serde::{Deserialize, Deserializer, Serializer};
    use zeroize::Zeroizing;

    pub fn serialize<S: Serializer>(
        attachments: &[Attachment],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(attachments.iter().map(|attachment| {
            let bytes = Zeroizing::new(attachment.to_bytes());
            B64.encode(&*bytes)
        }))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Attachment>, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|encoded| {
                let bytes = Zeroizing::new(
                    B64.decode(encoded.as_bytes())
                        .map_err(|_| D::Error::custom("attachment is not base64"))?,
                );
                Attachment::from_bytes(&bytes).map_err(D::Error::custom)
            })
            .collect()
    }
}

#[path = "history_changes.rs"]
mod changes;
pub use changes::refusal_text;

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
