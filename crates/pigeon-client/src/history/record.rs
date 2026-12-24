// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Turning what the client sends and receives into facts. A change names the
//! message it is about only by id, so it is matched here against the messages
//! held, by the rules every host follows (ADR 0014).

use pigeon_core::{MemberId, MessageChange, MessageChangeRefusal, PersonId};

use super::fact::{
    Content, Conversation, DeletionFact, EditFact, HistoryFact, MessageFact, MessageRef,
    ReactionFact, may_change,
};
use super::merge::Merge;
use super::people::{People, is_ephemeral, is_same_chat};
use super::rows::{Rows, better_sourced};
use super::told::Pending;
use super::{History, HistoryError, HistoryOrigin};
use crate::change::{Original, check};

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
                if let Some(fact) = resolve(merge, observed, now_ms)? {
                    merge.apply(fact, HistoryOrigin::ThisDevice)?;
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

    /// Whether to note the send of `observed` before the core runs it. Nothing
    /// typed in an ephemeral chat is written down, unless it changes a message
    /// history already holds.
    pub(crate) fn notes_send_of(&self, observed: &Observed) -> Result<bool, HistoryError> {
        let (conversation, changed) = match observed {
            Observed::Message { conversation, .. } => (conversation, None),
            Observed::Edit {
                conversation,
                message_id,
                ..
            }
            | Observed::Deletion {
                conversation,
                message_id,
                ..
            }
            | Observed::Reaction {
                conversation,
                message_id,
                ..
            } => (conversation, Some(message_id)),
            Observed::GroupName { .. } | Observed::Ephemeral { .. } => return Ok(true),
        };
        if !self.is_ephemeral(conversation)? {
            return Ok(true);
        }
        match changed {
            Some(id) => Ok(!messages_called(&self.rows(), conversation, id)?
                .0
                .is_empty()),
            None => Ok(false),
        }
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

pub(super) fn verdict(
    messages: &[MessageFact],
    conversation: &Conversation,
    by: &Author,
    change: MessageChange,
    now_ms: i64,
) -> Option<Result<(), MessageChangeRefusal>> {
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
pub(super) fn original<'a>(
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

/// The fact to keep, or `None` for what history leaves out: anything new in an
/// ephemeral chat, a change the rules refuse, and a reaction to a message it
/// does not hold.
fn resolve(
    merge: &mut Merge<'_>,
    observed: Observed,
    now_ms: i64,
) -> Result<Option<HistoryFact>, HistoryError> {
    match observed {
        Observed::Message {
            conversation,
            by,
            id,
            sent_at_ms,
            content,
        } => {
            if is_ephemeral(&merge.rows, merge.state, &conversation)? {
                return Ok(None);
            }
            Ok(Some(HistoryFact::Message(MessageFact {
                reference: reference(&conversation, by.device, &id),
                mine: by.is_me,
                group_person: by.group_person,
                conversation,
                recorded_at_ms: now_ms,
                sent_at_ms,
                content,
            })))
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
            let edit = |target: MessageRef| {
                HistoryFact::Edit(EditFact {
                    from: target.sender,
                    target,
                    edit_id: edit_id.clone(),
                    recorded_at_ms: now_ms,
                    text: text.clone(),
                })
            };
            resolve_change(merge, &conversation, by, &message_id, change, now_ms, edit)
        }
        Observed::Deletion {
            conversation,
            by,
            message_id,
        } => {
            let delete = MessageChange::Delete;
            let deletion = |target: MessageRef| {
                HistoryFact::Deletion(DeletionFact {
                    from: target.sender,
                    target,
                    mine: by.is_me,
                    recorded_at_ms: now_ms,
                    place: None,
                })
            };
            resolve_change(
                merge,
                &conversation,
                by,
                &message_id,
                delete,
                now_ms,
                deletion,
            )
        }
        Observed::Reaction {
            conversation,
            by,
            reaction_id,
            message_id,
            emoji,
        } => {
            let (messages, is_told) = messages_called(&merge.rows, &conversation, &message_id)?;
            let message = messages
                .into_iter()
                .filter(|message| message.conversation == conversation)
                .min_by_key(|message| message.recorded_at_ms);
            let Some(message) = message else {
                return Ok(None);
            };
            let reaction = HistoryFact::Reaction(ReactionFact {
                target: message.reference,
                from: by.device,
                mine: by.is_me,
                reaction_id,
                recorded_at_ms: now_ms,
                emoji,
            });
            if !is_told {
                return Ok(Some(reaction));
            }
            merge.keep_pending(Pending {
                change: reaction,
                by,
                conversation,
                is_shown: true,
                twin: None,
            })?;
            Ok(None)
        }
        Observed::GroupName { group, name } => Ok(Some(HistoryFact::GroupName {
            group,
            updated_at_ms: now_ms,
            name,
        })),
        Observed::Ephemeral { conversation, on } => {
            let names = People::load(&merge.rows)?.filed_under(&conversation);
            merge.state.ephemeral.retain(|chat| !names.contains(chat));
            if on {
                merge.state.ephemeral.push(conversation);
            }
            Ok(None)
        }
    }
}

/// The edit or deletion that `write` makes for the message it changes, if the
/// rules allow it. It is written as a change by the device that sent the
/// message, which is what everyone who reads it back checks. A change can come
/// before this device has the message, as when its history is still arriving. It
/// then waits for that device's own message with that id, so it can never touch
/// anyone else's. It waits too if only another device told of the message.
fn resolve_change(
    merge: &mut Merge<'_>,
    conversation: &Conversation,
    by: Author,
    message_id: &str,
    change: MessageChange,
    now_ms: i64,
    write: impl Fn(MessageRef) -> HistoryFact,
) -> Result<Option<HistoryFact>, HistoryError> {
    let (messages, is_told) = messages_called(&merge.rows, conversation, message_id)?;
    let verdict = verdict(&messages, conversation, &by, change, now_ms);
    let target = original(&messages, conversation, &by).map(|message| message.reference.clone());
    if !messages.is_empty() && !is_told {
        return Ok(target.filter(|_| verdict == Some(Ok(()))).map(write));
    }
    let own = reference(conversation, by.device, message_id);
    let mut waiting = Vec::new();
    if target.as_ref() != Some(&own) && !is_ephemeral(&merge.rows, merge.state, conversation)? {
        waiting.push((write(own), false));
    }
    waiting.extend(target.map(|target| (write(target), verdict == Some(Ok(())))));
    let ids: Vec<_> = waiting.iter().map(|(change, _)| change.id()).collect();
    for (change, is_shown) in waiting {
        merge.keep_pending(Pending {
            twin: ids.iter().copied().find(|id| *id != change.id()),
            change,
            by,
            conversation: *conversation,
            is_shown,
        })?;
    }
    Ok(None)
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
