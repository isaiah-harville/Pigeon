// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking over the messages a host kept itself before it used this history.

use super::fact::{
    Content, Conversation, DeletionFact, EditFact, HistoryFact, MessageFact, MessageRef, Place,
    ReactionFact,
};
use super::merge::Merge;
use super::notes::HistoryNote;
use super::{History, HistoryBody, HistoryError, HistoryOrigin, Reaction};

/// One message as the host's own history had it, in the shape
/// [`HistoryMessage`](super::HistoryMessage) gives it back.
#[derive(Clone, PartialEq, Eq)]
pub struct ImportedMessage {
    pub message: MessageRef,
    pub conversation: Conversation,
    /// Whether this person sent it.
    pub mine: bool,
    /// When this device sent or received it. It decides the order, and how
    /// long the message can still be changed.
    pub recorded_at_ms: i64,
    /// What the sender says, or 0.
    pub sent_at_ms: i64,
    pub body: HistoryBody,
    pub reactions: Vec<Reaction>,
}

/// Everything a host hands over at once.
#[derive(Clone, Default)]
pub struct HistoryImport {
    pub messages: Vec<ImportedMessage>,
    /// Messages the user deleted here, so that a late copy stays away.
    pub removed: Vec<MessageRef>,
    /// Chats that are ephemeral. See [`History::set_ephemeral`].
    pub ephemeral: Vec<Conversation>,
    pub notes: Vec<HistoryNote>,
}

impl History {
    /// Takes over a host's own history in one transaction: after a crash or an
    /// error, history holds all of it or none. Doing it again changes nothing.
    ///
    /// Read the messages back with [`History::messages`] and compare them
    /// before you delete your copy. A message too large for an entry is left
    /// out, and one that history had deleted stays deleted.
    pub fn import_messages(
        &mut self,
        import: &HistoryImport,
        now_ms: i64,
    ) -> Result<(), HistoryError> {
        self.change(|merge| {
            for message in &import.messages {
                for fact in facts(message, now_ms) {
                    match merge.apply(fact, HistoryOrigin::ThisDevice) {
                        Err(HistoryError::TooLarge) => break,
                        applied => applied?,
                    };
                }
            }
            merge.remove_messages(import.removed.iter().map(MessageRef::fact_id))?;
            set_ephemeral(merge, &import.ephemeral);
            import
                .notes
                .iter()
                .try_for_each(|note| merge.rows.put_note(note))
        })
    }

    /// Replaces the list of chats that are ephemeral, of which history records
    /// nothing new. The client keeps the list up to date from what is sent and
    /// received. A host that ends an ephemeral chat in another way, such as by
    /// blocking someone, or that moved from another device, sets it here
    /// before it reads events.
    pub fn set_ephemeral(&mut self, chats: &[Conversation]) -> Result<(), HistoryError> {
        self.change(|merge| {
            set_ephemeral(merge, chats);
            Ok(())
        })
    }
}

fn set_ephemeral(merge: &mut Merge<'_>, chats: &[Conversation]) {
    merge.state.ephemeral = chats.to_vec();
}

/// The message as first sent, then what happened to it. Each change gets an id
/// that follows from its place, so an import that repeats writes the same facts.
/// A reaction is as old as its message, but never later than now, or the next
/// one could not replace it on a message whose date is ahead of the clock.
fn facts(imported: &ImportedMessage, now_ms: i64) -> Vec<HistoryFact> {
    let target = &imported.message;
    let at_ms = imported.recorded_at_ms;
    let message = |content| {
        HistoryFact::Message(MessageFact {
            reference: target.clone(),
            mine: imported.mine,
            group_person: None,
            conversation: imported.conversation,
            recorded_at_ms: at_ms,
            sent_at_ms: imported.sent_at_ms,
            content,
        })
    };
    let mut facts = match &imported.body {
        HistoryBody::Deleted => {
            return vec![HistoryFact::Deletion(DeletionFact {
                target: target.clone(),
                from: *target.sender(),
                mine: imported.mine,
                recorded_at_ms: at_ms,
                place: Some(Place {
                    at_ms,
                    conversation: imported.conversation,
                }),
            })];
        }
        HistoryBody::Screenshot => vec![message(Content::Screenshot)],
        HistoryBody::RelaysShared(urls) => vec![message(Content::RelaysShared(urls.clone()))],
        HistoryBody::Text {
            text,
            earlier,
            reply,
            link_preview,
            preview_image,
            attachments,
        } => {
            let mut versions = earlier.iter().chain([text]);
            let first = versions.next().cloned().unwrap_or_default();
            let mut facts = vec![message(Content::Text {
                text: first,
                reply: reply.clone(),
                link_preview: link_preview.clone(),
                preview_image: *preview_image,
                attachments: attachments.clone(),
            })];
            facts.extend(versions.zip(1..).map(|(text, number)| {
                HistoryFact::Edit(EditFact {
                    target: target.clone(),
                    from: *target.sender(),
                    edit_id: format!("imported-{number}"),
                    recorded_at_ms: at_ms + number,
                    text: text.clone(),
                })
            }));
            facts
        }
    };
    facts.extend(imported.reactions.iter().map(|reaction| {
        HistoryFact::Reaction(ReactionFact {
            target: target.clone(),
            from: reaction.from,
            mine: reaction.mine,
            reaction_id: "imported".into(),
            recorded_at_ms: at_ms.min(now_ms),
            emoji: Some(reaction.emoji.clone()),
        })
    }));
    facts
}
