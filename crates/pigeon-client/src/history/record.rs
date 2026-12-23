// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Turning what the client sends and receives into facts. A change names the
//! message it is about only by id, so it is matched here against the messages
//! held, by the rules every host follows (ADR 0014).

use pigeon_core::{MemberId, MessageChange, MessageChangeRefusal, PersonId};

use super::fact::{
    may_change, Content, Conversation, DeletionFact, EditFact, HistoryFact, MessageFact,
    MessageRef, ReactionFact,
};
use super::merge::Merge;
use super::people::{is_ephemeral, is_same_chat, People};
use super::rows::{better_sourced, Rows};
use super::{History, HistoryError, HistoryOrigin};
use crate::change::{check, Original};

/// Who did something, as the core authenticated them. `is_me` also holds for
/// another device of this user's.
#[derive(Clone, Copy)]
pub(crate) struct Author {
    pub(crate) device: MemberId,
    pub(crate) is_me: bool,
    /// Whose device it is, in a group of persons whose list this client holds.
    pub(crate) group_person: Option<PersonId>,
}

/// Something the core sent or received.
#[derive(Clone)]
pub(crate) enum Observed {
    Message {
        conversation: Conversation,
        by: Author,
        id: String,
        sent_at_ms: i64,
        content: Content,
    },
    Edit {
        conversation: Conversation,
        by: Author,
        edit_id: String,
        message_id: String,
        text: String,
    },
    Deletion {
        conversation: Conversation,
        by: Author,
        message_id: String,
    },
    Reaction {
        conversation: Conversation,
        by: Author,
        reaction_id: String,
        message_id: String,
        emoji: Option<String>,
    },
    GroupName {
        group: [u8; 32],
        name: String,
    },
    Ephemeral {
        conversation: Conversation,
        on: bool,
    },
}

impl History {
    /// Records `observed`, and forgets the send it came from, if any. Doing it
    /// again after a crash changes nothing.
    pub(crate) fn record(
        &mut self,
        observed: Vec<Observed>,
        send: Option<i64>,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        if observed.is_empty() && send.is_none() {
            return Ok(());
        }
        let now_ms = self.tick(now_ms);
        self.change(|merge| {
            for observed in observed {
                for (fact, origin) in resolve(merge, observed, now_ms)? {
                    match origin {
                        HistoryOrigin::Device(by) => merge.change_told(fact, by)?,
                        _ => drop(merge.apply(fact, origin)?),
                    }
                }
            }
            if let Some(send) = send {
                merge
                    .rows
                    .db
                    .prepare_cached("DELETE FROM sends WHERE id = ?1")?
                    .execute([send])?;
            }
            Ok(())
        })
    }

    /// The messages of these ids that others sent in `conversation`.
    pub(crate) fn received(
        &self,
        conversation: &Conversation,
        message_ids: &[String],
    ) -> Result<Vec<MessageRef>, HistoryError> {
        let rows = self.rows();
        let mut received = Vec::new();
        for id in message_ids {
            received.extend(
                messages_called(&rows, conversation, id)?
                    .0
                    .into_iter()
                    .filter(|message| !message.mine && message.conversation == *conversation)
                    .map(|message| message.reference),
            );
        }
        Ok(received)
    }

    /// Whether `by` may make `change` now, or `None` when history does not
    /// hold the message and cannot say.
    pub(crate) fn check_change(
        &self,
        conversation: &Conversation,
        message_id: &str,
        by: &Author,
        change: MessageChange,
        now_ms: i64,
    ) -> Result<Option<Result<(), MessageChangeRefusal>>, HistoryError> {
        let messages = messages_called(&self.rows(), conversation, message_id)?.0;
        Ok(verdict(&messages, conversation, by, change, now_ms))
    }
}

fn verdict(
    messages: &[MessageFact],
    conversation: &Conversation,
    by: &Author,
    change: MessageChange,
    now_ms: i64,
) -> Option<Result<(), MessageChangeRefusal>> {
    // One held in another chat is not what this change is about either.
    let Some(original) = original(messages, conversation, by) else {
        return (!messages.is_empty()).then_some(Err(MessageChangeRefusal::NotOriginalSender));
    };
    let sender = hex::encode(original.reference.sender.as_bytes());
    Some(check(
        change,
        Original {
            sender: &sender,
            recorded_at_ms: original.recorded_at_ms,
            deleted: false,
            has_attachments: matches!(&original.content,
                Content::Text { attachments, .. } if !attachments.is_empty()),
        },
        &sender,
        now_ms,
    ))
}

/// The message among `messages` that `by` may change. In a chat between two
/// people with accounts, and in a group of persons, that is one any device of
/// theirs sent; elsewhere the others cannot tell that two devices are one
/// person's.
fn original<'a>(
    messages: &'a [MessageFact],
    conversation: &Conversation,
    by: &Author,
) -> Option<&'a MessageFact> {
    let between_people = matches!(conversation, Conversation::Direct(PersonId::Account(_)));
    messages.iter().find(|message| {
        message.conversation == *conversation
            && (may_change(&by.device, &message.reference.sender)
                || between_people && message.mine == by.is_me
                || by.group_person.is_some() && message.group_person == by.group_person)
    })
}

/// The facts to keep. None for what history leaves out: anything new in an
/// ephemeral chat, a change the rules refuse, and a reaction to a message it
/// does not hold.
fn resolve(
    merge: &mut Merge<'_>,
    observed: Observed,
    now_ms: i64,
) -> Result<Vec<(HistoryFact, HistoryOrigin)>, HistoryError> {
    let here = |fact| vec![(fact, HistoryOrigin::ThisDevice)];
    Ok(match observed {
        Observed::Message {
            conversation,
            by,
            id,
            sent_at_ms,
            content,
        } => {
            if is_ephemeral(&merge.rows, merge.state, &conversation)? {
                return Ok(Vec::new());
            }
            here(HistoryFact::Message(MessageFact {
                reference: reference(&conversation, by.device, &id),
                mine: by.is_me,
                group_person: by.group_person,
                conversation,
                recorded_at_ms: now_ms,
                sent_at_ms,
                content,
            }))
        }
        Observed::Edit {
            conversation,
            by,
            edit_id,
            message_id,
            text,
        } => {
            let change = MessageChange::Edit {
                empty_text: text.is_empty(),
            };
            let targets = targets(merge, &conversation, by, &message_id, change, now_ms)?;
            let edit = |(target, origin): (MessageRef, HistoryOrigin)| {
                let edit = EditFact {
                    from: target.sender,
                    target,
                    edit_id: edit_id.clone(),
                    recorded_at_ms: now_ms,
                    text: text.clone(),
                };
                (HistoryFact::Edit(edit), origin)
            };
            targets.into_iter().map(edit).collect()
        }
        Observed::Deletion {
            conversation,
            by,
            message_id,
        } => {
            let change = MessageChange::Delete;
            let mut facts = Vec::new();
            for (target, origin) in targets(merge, &conversation, by, &message_id, change, now_ms)?
            {
                if origin.is_word() {
                    merge.delete_told(&target, now_ms)?;
                    continue;
                }
                facts.extend(here(HistoryFact::Deletion(DeletionFact {
                    from: target.sender,
                    target,
                    mine: by.is_me,
                    recorded_at_ms: now_ms,
                    place: None,
                })));
            }
            facts
        }
        Observed::Reaction {
            conversation,
            by,
            reaction_id,
            message_id,
            emoji,
        } => {
            let (messages, origin) = held_messages(&merge.rows, &conversation, &message_id, by)?;
            let messages = messages.into_iter();
            messages
                .filter(|message| message.conversation == conversation)
                .min_by_key(|message| message.recorded_at_ms)
                .map(|message| {
                    let reaction = ReactionFact {
                        target: message.reference,
                        from: by.device,
                        mine: by.is_me,
                        reaction_id,
                        recorded_at_ms: now_ms,
                        emoji,
                    };
                    (HistoryFact::Reaction(reaction), origin)
                })
                .into_iter()
                .collect()
        }
        Observed::GroupName { group, name } => here(HistoryFact::GroupName {
            group,
            updated_at_ms: now_ms,
            name,
        }),
        Observed::Ephemeral { conversation, on } => {
            let names = People::load(&merge.rows)?.filed_under(&conversation);
            merge.state.ephemeral.retain(|chat| !names.contains(chat));
            if on {
                merge.state.ephemeral.push(conversation);
            }
            Vec::new()
        }
    })
}

/// The message an edit or deletion by `by` changes, if the rules allow it. It
/// is written as a change by the device that sent the message, which is what
/// everyone who reads it back checks. A change can come before this device has
/// the message, as when its history is still arriving. It is then kept against
/// that device's own message with that id, so it can never touch anyone
/// else's.
///
/// A message that only another device vouches for counts as one this device does
/// not have. The change reaches that copy too, and stays on this device until a
/// better source has the message.
fn targets(
    merge: &Merge<'_>,
    conversation: &Conversation,
    by: Author,
    message_id: &str,
    change: MessageChange,
    now_ms: i64,
) -> Result<Vec<(MessageRef, HistoryOrigin)>, HistoryError> {
    let (messages, origin) = held_messages(&merge.rows, conversation, message_id, by)?;
    if !messages.is_empty() && !origin.is_word() {
        return Ok(
            match verdict(&messages, conversation, &by, change, now_ms) {
                Some(Ok(())) => original(&messages, conversation, &by)
                    .map(|message| (message.reference.clone(), origin))
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            },
        );
    }
    if is_ephemeral(&merge.rows, merge.state, conversation)? {
        return Ok(Vec::new());
    }
    let own = reference(conversation, by.device, message_id);
    let told = original(&messages, conversation, &by)
        .map(|message| message.reference.clone())
        .filter(|told| told.fact_id() != own.fact_id());
    let told = told.map(|told| (told, origin));
    Ok([(own, HistoryOrigin::ThisDevice)]
        .into_iter()
        .chain(told)
        .collect())
}

/// The messages with this id, and what a change to them by `by` counts as. If
/// only another device told of them, it is the word of `by`, which goes where
/// they go.
fn held_messages(
    rows: &Rows<'_>,
    conversation: &Conversation,
    message_id: &str,
    by: Author,
) -> Result<(Vec<MessageFact>, HistoryOrigin), HistoryError> {
    let (messages, is_told) = messages_called(rows, conversation, message_id)?;
    let origin = if is_told {
        HistoryOrigin::Device(by.device)
    } else {
        HistoryOrigin::ThisDevice
    };
    Ok((messages, origin))
}

/// The messages with this id, and whether only another device told of them. One
/// of the same chat under an earlier name is given as if it were filed under
/// `conversation`.
fn messages_called(
    rows: &Rows<'_>,
    conversation: &Conversation,
    message_id: &str,
) -> Result<(Vec<MessageFact>, bool), HistoryError> {
    let mut messages = Vec::new();
    let mut is_told = false;
    for held in better_sourced(rows.messages_with_id(group(conversation), message_id)?) {
        is_told = held.origin.is_word();
        if let HistoryFact::Message(mut message) = held.fact {
            if is_same_chat(rows, &message.conversation, conversation)? {
                message.conversation = *conversation;
            }
            messages.push(message);
        }
    }
    Ok((messages, is_told))
}

fn group(conversation: &Conversation) -> Option<&[u8; 32]> {
    match conversation {
        Conversation::Direct(_) => None,
        Conversation::Group(id) => Some(id),
    }
}

fn reference(conversation: &Conversation, sender: MemberId, id: &str) -> MessageRef {
    match conversation {
        Conversation::Direct(_) => MessageRef::direct(sender, id),
        Conversation::Group(group) => MessageRef::group(*group, sender, id),
    }
}
