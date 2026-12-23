// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Turning what the client sends and receives into facts. A change names the
//! message it is about only by id, so it is matched here against the messages
//! held, by the rules every host follows (ADR 0014).

use pigeon_core::{MemberId, MessageChange, MessageChangeRefusal};

use super::fact::{
    may_change, Content, Conversation, DeletionFact, EditFact, HistoryFact, MessageFact,
    MessageRef, ReactionFact,
};
use super::merge::Merge;
use super::{History, HistoryError, HistoryOrigin};
use crate::change::{check, Original};

/// Something the core sent or received. `from` is always the sender the core
/// authenticated.
#[derive(Clone)]
pub(crate) enum Observed {
    Message {
        conversation: Conversation,
        from: MemberId,
        id: String,
        sent_at_ms: i64,
        content: Content,
    },
    Edit {
        conversation: Conversation,
        from: MemberId,
        edit_id: String,
        message_id: String,
        text: String,
    },
    Deletion {
        conversation: Conversation,
        from: MemberId,
        message_id: String,
    },
    Reaction {
        conversation: Conversation,
        from: MemberId,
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
        let me = self.me;
        self.change(|merge| {
            for observed in observed {
                if let Some(fact) = resolve(merge, observed, &me, now_ms)? {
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

    /// Whether `from` may make `change` now, or `None` when history does not
    /// hold the message and cannot say.
    pub(crate) fn check_change(
        &self,
        conversation: &Conversation,
        message_id: &str,
        from: &MemberId,
        change: MessageChange,
        now_ms: i64,
    ) -> Result<Option<Result<(), MessageChangeRefusal>>, HistoryError> {
        let held = self
            .rows()
            .messages_with_id(group(conversation), message_id)?;
        let messages: Vec<_> = held
            .into_iter()
            .filter_map(|held| message(held.fact))
            .collect();
        Ok(verdict(&messages, conversation, from, change, now_ms))
    }
}

fn verdict(
    messages: &[MessageFact],
    conversation: &Conversation,
    from: &MemberId,
    change: MessageChange,
    now_ms: i64,
) -> Option<Result<(), MessageChangeRefusal>> {
    // One held in another chat is not what this change is about either.
    let Some(original) = messages.iter().find(|message| {
        message.conversation == *conversation && may_change(from, &message.reference.sender)
    }) else {
        return (!messages.is_empty()).then_some(Err(MessageChangeRefusal::NotOriginalSender));
    };
    // `may_change` decided who; `check` applies the windows and the rest.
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

/// The fact to keep, or `None` for what history leaves out: anything new in an
/// ephemeral chat, a change the rules refuse, and a reaction to a message it
/// does not hold.
fn resolve(
    merge: &mut Merge<'_>,
    observed: Observed,
    me: &MemberId,
    now_ms: i64,
) -> Result<Option<HistoryFact>, HistoryError> {
    Ok(match observed {
        Observed::Message {
            conversation,
            from,
            id,
            sent_at_ms,
            content,
        } => {
            if merge.state.ephemeral.contains(&conversation) {
                return Ok(None);
            }
            Some(HistoryFact::Message(MessageFact {
                reference: reference(&conversation, from, &id),
                mine: from == *me,
                conversation,
                recorded_at_ms: now_ms,
                sent_at_ms,
                content,
            }))
        }
        Observed::Edit {
            conversation,
            from,
            edit_id,
            message_id,
            text,
        } => {
            let change = MessageChange::Edit {
                empty_text: text.is_empty(),
            };
            target(merge, &conversation, from, &message_id, change, now_ms)?.map(|target| {
                HistoryFact::Edit(EditFact {
                    target,
                    from,
                    edit_id,
                    recorded_at_ms: now_ms,
                    text,
                })
            })
        }
        Observed::Deletion {
            conversation,
            from,
            message_id,
        } => target(
            merge,
            &conversation,
            from,
            &message_id,
            MessageChange::Delete,
            now_ms,
        )?
        .map(|target| {
            HistoryFact::Deletion(DeletionFact {
                target,
                from,
                mine: from == *me,
                recorded_at_ms: now_ms,
                place: None,
            })
        }),
        Observed::Reaction {
            conversation,
            from,
            reaction_id,
            message_id,
            emoji,
        } => held_messages(merge, &conversation, &message_id)?
            .into_iter()
            .filter(|message| message.conversation == conversation)
            .min_by_key(|message| message.recorded_at_ms)
            .map(|message| {
                HistoryFact::Reaction(ReactionFact {
                    target: message.reference,
                    from,
                    mine: from == *me,
                    reaction_id,
                    recorded_at_ms: now_ms,
                    emoji,
                })
            }),
        Observed::GroupName { group, name } => Some(HistoryFact::GroupName {
            group,
            updated_at_ms: now_ms,
            name,
        }),
        Observed::Ephemeral { conversation, on } => {
            merge.state.ephemeral.retain(|chat| *chat != conversation);
            if on {
                merge.state.ephemeral.push(conversation);
            }
            None
        }
    })
}

/// The message an edit or deletion by `from` changes, if the rules allow it.
/// A change can come before this device has the message, as when its history is
/// still arriving. It is then kept against `from`'s own message with that id,
/// so it can never touch anyone else's.
fn target(
    merge: &Merge<'_>,
    conversation: &Conversation,
    from: MemberId,
    message_id: &str,
    change: MessageChange,
    now_ms: i64,
) -> Result<Option<MessageRef>, HistoryError> {
    let messages = held_messages(merge, conversation, message_id)?;
    match verdict(&messages, conversation, &from, change, now_ms) {
        Some(Err(_)) => Ok(None),
        Some(Ok(())) => Ok(messages
            .into_iter()
            .find(|message| {
                message.conversation == *conversation
                    && may_change(&from, &message.reference.sender)
            })
            .map(|message| message.reference)),
        None if merge.state.ephemeral.contains(conversation) => Ok(None),
        None => Ok(Some(reference(conversation, from, message_id))),
    }
}

fn held_messages(
    merge: &Merge<'_>,
    conversation: &Conversation,
    message_id: &str,
) -> Result<Vec<MessageFact>, HistoryError> {
    let held = merge
        .rows
        .messages_with_id(group(conversation), message_id)?;
    Ok(held
        .into_iter()
        .filter_map(|held| message(held.fact))
        .collect())
}

fn message(fact: HistoryFact) -> Option<MessageFact> {
    match fact {
        HistoryFact::Message(message) => Some(message),
        _ => None,
    }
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
