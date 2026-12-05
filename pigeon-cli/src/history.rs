// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The terminal client's message history, sealed in its vault under its own
//! label. The client hands events over at least once; history records each
//! one, seals, and only then acknowledges it, deduplicating by message id.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use pigeon_client::client::{now_ms, Client};
use pigeon_client::event::{ContactRef, EventBody};
use pigeon_client::vault::{Vault, VaultError};

use crate::Result;

const LABEL: &str = "history";
/// Where history lived before it moved out of `pigeon-client`, beside the
/// contact directory. Read only when `history` is missing.
const LEGACY_LABEL: &str = "app";
const MAX_PER_CONTACT: usize = 2_000;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Delivery {
    Sent,
    Delivered,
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
}

pub struct History {
    vault: Arc<Vault>,
    sealed: Sealed,
}

impl History {
    pub fn open(vault: Arc<Vault>) -> Result<Self> {
        let bytes = match vault.load(LABEL)? {
            Some(bytes) => Some(bytes),
            None => vault.load(LEGACY_LABEL)?,
        };
        let sealed = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| VaultError::Corrupt("message history"))?,
            None => Sealed::default(),
        };
        Ok(Self { vault, sealed })
    }

    pub fn of(&self, member_id: &str) -> &[HistoryEntry] {
        self.sealed
            .history
            .get(member_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Adds something this user did and seals it.
    pub fn record(&mut self, member_id: &str, entry: HistoryEntry) -> Result<()> {
        self.push(member_id, entry);
        self.save()
    }

    /// Hands every pending event to `show` if it is new to history, seals
    /// history, and then acknowledges the event. A crash before the ack
    /// redelivers the event, and the duplicate changes nothing.
    pub fn drain(
        &mut self,
        client: &Mutex<Client>,
        mut show: impl FnMut(&EventBody),
    ) -> Result<()> {
        loop {
            let Some(event) = client.lock().unwrap().next_event()? else {
                return Ok(());
            };
            if self.apply(&event.body) {
                self.save()?;
                show(&event.body);
            }
            client.lock().unwrap().ack(&event.id)?;
        }
    }

    /// Records an event. Returns whether history changed.
    fn apply(&mut self, body: &EventBody) -> bool {
        match body {
            EventBody::Message {
                from,
                message_id,
                text,
                ..
            } => self.push_new(
                from,
                HistoryEntry::message(message_id.clone(), false, text.clone()),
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
            EventBody::Activity {
                from,
                activity_id,
                text,
            } => self.push_new(
                from,
                HistoryEntry::system(activity_id.clone(), false, text.clone()),
            ),
            // The terminal client has no group chats.
            EventBody::GroupCreated { .. }
            | EventBody::GroupMessage { .. }
            | EventBody::GroupActivity { .. }
            | EventBody::GroupChanged { .. }
            | EventBody::GroupInviteeNotAdded { .. }
            | EventBody::GroupSecurityWarning { .. } => false,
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
            Some(entry) if entry.delivery != Some(Delivery::Delivered) => {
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

    fn save(&self) -> Result<()> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&self.sealed).map_err(|_| VaultError::Corrupt("message history"))?,
        );
        self.vault.store(LABEL, &bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ada() -> ContactRef {
        ContactRef {
            member_id: "ab".repeat(48),
            name: "Ada".into(),
        }
    }

    fn history(dir: &std::path::Path) -> History {
        let vault = Vault::create(
            dir,
            "pw",
            pigeon_client::vault::KdfCost {
                m_cost_kib: 256,
                t_cost: 1,
                p_cost: 1,
            },
        )
        .unwrap();
        History::open(Arc::new(vault)).unwrap()
    }

    #[test]
    fn a_redelivered_message_is_recorded_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(dir.path());
        let body = EventBody::Message {
            from: ada(),
            message_id: "m1".into(),
            text: "hi".into(),
            request: false,
            link_preview: None,
            attachments: Vec::new(),
        };
        assert!(history.apply(&body));
        assert!(!history.apply(&body));
        assert_eq!(history.of(&ada().member_id).len(), 1);
    }

    #[test]
    fn a_sent_mark_never_lowers_delivered() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(dir.path());
        history
            .record(
                &ada().member_id,
                HistoryEntry::message("m1".into(), true, "hi".into()),
            )
            .unwrap();
        let delivered = EventBody::Delivered {
            to: ada(),
            message_id: "m1".into(),
        };
        assert!(history.apply(&delivered));
        assert!(!history.apply(&delivered));
        assert!(!history.apply(&EventBody::Sent {
            message_id: "m1".into()
        }));
        assert_eq!(
            history.of(&ada().member_id)[0].delivery,
            Some(Delivery::Delivered)
        );
        assert!(!history.apply(&EventBody::Sent {
            message_id: "a receipt".into()
        }));
    }

    #[test]
    fn history_sealed_under_the_legacy_label_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(dir.path());
        history
            .record(
                &ada().member_id,
                HistoryEntry::message("m1".into(), true, "old".into()),
            )
            .unwrap();
        let bytes = history.vault.load(LABEL).unwrap().unwrap();
        history.vault.store(LEGACY_LABEL, &bytes).unwrap();
        std::fs::remove_file(dir.path().join("history.sealed")).unwrap();

        let reopened = History::open(history.vault.clone()).unwrap();
        assert_eq!(reopened.of(&ada().member_id)[0].text, "old");
    }
}
