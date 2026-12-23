// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Live changes to messages that this device knows only from another of the
//! person's devices. They show on that copy and stay here. They become this
//! device's own once a better source brings the same message, so what was told
//! never decides which message a change reaches in the person's store.

use std::collections::BTreeSet;

use pigeon_core::{MemberId, PersonId};
use prost::Message;

use super::fact::{Conversation, DeletionFact, FactId, HistoryFact, MessageFact, MessageRef};
use super::merge::Merge;
use super::people::is_same_chat;
use super::rows::Held;
use super::{HistoryError, HistoryOrigin};

#[derive(Clone, Default)]
pub(super) struct Told {
    /// Edits and reactions that arrived live.
    live: BTreeSet<FactId>,
    deleted: Vec<Deleted>,
}

/// A told message that its sender deleted live.
#[derive(Clone)]
struct Deleted {
    message: FactId,
    filed: Filed,
    recorded_at_ms: i64,
}

/// What a change was matched by, besides the message's id.
#[derive(Clone, PartialEq, Eq)]
struct Filed {
    conversation: Conversation,
    mine: bool,
    group_person: Option<PersonId>,
}

impl Filed {
    fn of(message: &MessageFact) -> Self {
        Self {
            conversation: message.conversation,
            mine: message.mine,
            group_person: message.group_person,
        }
    }
}

#[derive(Clone, PartialEq, Message)]
pub(super) struct WireTold {
    #[prost(bytes = "vec", repeated, tag = "1")]
    live: Vec<Vec<u8>>,
    #[prost(message, repeated, tag = "2")]
    deleted: Vec<WireDeleted>,
}

#[derive(Clone, PartialEq, Message)]
struct WireDeleted {
    #[prost(bytes = "vec", tag = "1")]
    message: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    conversation: Vec<u8>,
    #[prost(bool, tag = "3")]
    mine: bool,
    /// Written as the 1:1 chat with that person.
    #[prost(bytes = "vec", optional, tag = "4")]
    group_person: Option<Vec<u8>>,
    #[prost(int64, tag = "5")]
    recorded_at_ms: i64,
}

impl Told {
    /// The change is gone, so one that is told later under its id is not live.
    pub(super) fn forget(&mut self, change: FactId) {
        self.live.remove(&change);
    }

    pub(super) fn to_wire(&self) -> WireTold {
        let deleted = self.deleted.iter().map(|deleted| WireDeleted {
            message: deleted.message.0.to_vec(),
            conversation: deleted.filed.conversation.to_bytes(),
            mine: deleted.filed.mine,
            group_person: deleted
                .filed
                .group_person
                .map(|person| Conversation::Direct(person).to_bytes()),
            recorded_at_ms: deleted.recorded_at_ms,
        });
        WireTold {
            live: self.live.iter().map(|id| id.0.to_vec()).collect(),
            deleted: deleted.collect(),
        }
    }

    pub(super) fn from_wire(wire: WireTold) -> Option<Self> {
        let id = |bytes: Vec<u8>| bytes.try_into().ok().map(FactId);
        let deleted = wire.deleted.into_iter().map(|deleted| {
            let group_person = match deleted.group_person {
                Some(bytes) => match Conversation::from_bytes(&bytes)? {
                    Conversation::Direct(person) => Some(person),
                    Conversation::Group(_) => return None,
                },
                None => None,
            };
            Some(Deleted {
                message: id(deleted.message)?,
                filed: Filed {
                    conversation: Conversation::from_bytes(&deleted.conversation)?,
                    mine: deleted.mine,
                    group_person,
                },
                recorded_at_ms: deleted.recorded_at_ms,
            })
        });
        Some(Self {
            live: wire.live.into_iter().map(id).collect::<Option<_>>()?,
            deleted: deleted.collect::<Option<_>>()?,
        })
    }
}

impl Merge<'_> {
    /// Shows a live edit or reaction on a told message, in place of what a
    /// device told under the same id.
    pub(super) fn change_told(
        &mut self,
        change: HistoryFact,
        by: MemberId,
    ) -> Result<(), HistoryError> {
        self.state.told.live.insert(change.id());
        self.rows.put(&Held {
            fact: change,
            origin: HistoryOrigin::Device(by),
            outbox: false,
        })
    }

    /// Drops a told message that its sender deleted, and remembers it, so that
    /// no device tells of it again.
    pub(super) fn delete_told(
        &mut self,
        message: &MessageRef,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        let id = message.fact_id();
        if let Some(Held {
            fact: HistoryFact::Message(told),
            ..
        }) = self.rows.get(id)?
        {
            self.state.told.deleted.push(Deleted {
                message: id,
                filed: Filed::of(&told),
                recorded_at_ms: now_ms,
            });
        }
        self.forget_told(id)
    }

    /// Drops a told message with every change to it.
    pub(super) fn forget_told(&mut self, message: FactId) -> Result<(), HistoryError> {
        let changes = self.rows.changes_to(message)?.into_iter();
        for held in changes.chain(self.rows.get(message)?) {
            self.state.told.live.remove(&held.fact.id());
            self.rows.delete(&held.fact)?;
        }
        Ok(())
    }

    pub(super) fn is_told_deleted(&self, message: FactId) -> bool {
        let mut deleted = self.state.told.deleted.iter();
        deleted.any(|deleted| deleted.message == message)
    }

    /// The live deletion of the told copy of `message`, now that a better
    /// source has it. It holds only if that copy was the same message.
    pub(super) fn take_told_deletion(
        &mut self,
        message: &MessageFact,
    ) -> Result<Option<DeletionFact>, HistoryError> {
        let id = message.reference.fact_id();
        let mut deleted = self.state.told.deleted.iter();
        let Some(at) = deleted.position(|deleted| deleted.message == id) else {
            return Ok(None);
        };
        let deleted = self.state.told.deleted[at].clone();
        if !self.is_same(&deleted.filed, message)? {
            return Ok(None);
        }
        self.state.told.deleted.remove(at);
        Ok(Some(DeletionFact {
            target: message.reference.clone(),
            from: message.reference.sender,
            mine: message.mine,
            recorded_at_ms: deleted.recorded_at_ms,
            place: HistoryFact::Message(message.clone()).place(),
        }))
    }

    /// A better source has `told` as `better`. What devices told about it goes,
    /// and live changes to it become this device's own if it is the same
    /// message.
    pub(super) fn replace_told(
        &mut self,
        told: &HistoryFact,
        better: &HistoryFact,
    ) -> Result<(), HistoryError> {
        let is_same = match (told, better) {
            (HistoryFact::Message(told), HistoryFact::Message(better)) => {
                self.is_same(&Filed::of(told), better)?
            }
            _ => false,
        };
        for held in self.rows.changes_to(better.id())? {
            if !held.origin.is_word() {
                continue;
            }
            let is_live = self.state.told.live.remove(&held.fact.id());
            self.rows.delete(&held.fact)?;
            if is_same && is_live {
                self.rows.put(&Held {
                    fact: held.fact,
                    origin: HistoryOrigin::ThisDevice,
                    outbox: true,
                })?;
            }
        }
        Ok(())
    }

    fn is_same(&self, told: &Filed, better: &MessageFact) -> Result<bool, HistoryError> {
        Ok(told.mine == better.mine
            && told.group_person == better.group_person
            && is_same_chat(&self.rows, &told.conversation, &better.conversation)?)
    }
}
