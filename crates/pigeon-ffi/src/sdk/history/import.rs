// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Notes an app files beside its chats, and taking over the history an app
//! kept itself.

use std::path::PathBuf;

use pigeon_client::client::now_ms;
use pigeon_client::history::{self, Conversation, MessageRef};
use pigeon_client::vault::Vault;

use super::types::member;
use super::{HistoryBody, HistoryConversation, HistoryMessageRef, HistoryReaction};
use crate::sdk::{Attachment, MessagingClient, MessagingError};

/// Bytes an app files under a chat and an id of its choice, such as whether a
/// message was delivered. They are sealed beside the messages, stay on this
/// device, and mean nothing to the client.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryNote {
    pub conversation: HistoryConversation,
    pub id: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryNoteRef {
    pub conversation: HistoryConversation,
    pub id: String,
}

/// One message as the app's own history had it.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportedMessage {
    pub message: HistoryMessageRef,
    pub conversation: HistoryConversation,
    /// Whether this user sent it.
    pub mine: bool,
    /// When this device sent or received it. It decides the order, and how
    /// long the message can still be changed.
    pub recorded_at_ms: i64,
    /// What the sender says, or 0.
    pub sent_at_ms: i64,
    pub body: HistoryBody,
    pub reactions: Vec<HistoryReaction>,
}

/// Everything an app hands over at once.
#[derive(Clone, uniffi::Record)]
pub struct HistoryImport {
    pub messages: Vec<ImportedMessage>,
    /// Messages the user deleted here, so that a late copy stays away.
    #[uniffi(default)]
    pub removed: Vec<HistoryMessageRef>,
    /// Chats that are ephemeral. See `set_ephemeral_history_chats`.
    #[uniffi(default)]
    pub ephemeral: Vec<HistoryConversation>,
    #[uniffi(default)]
    pub notes: Vec<HistoryNote>,
}

#[uniffi::export]
impl MessagingClient {
    /// Every note, in the order first written.
    pub fn history_notes(&self) -> Result<Vec<HistoryNote>, MessagingError> {
        self.history(|history| Ok(history.notes()?.into_iter().map(Into::into).collect()))
    }

    /// Writes `put` over any note with the same chat and id, and deletes
    /// `deleted`, all or nothing. `clear_history` deletes the chat's notes and
    /// `delete_all_history` deletes every note. Deleting one message leaves its
    /// note to you.
    #[uniffi::method(default(deleted = []))]
    pub fn change_history_notes(
        &self,
        put: Vec<HistoryNote>,
        deleted: Vec<HistoryNoteRef>,
    ) -> Result<(), MessagingError> {
        let put = converted(put)?;
        let deleted = deleted
            .into_iter()
            .map(|note| Ok((note.conversation.try_into()?, note.id)))
            .collect::<Result<Vec<_>, MessagingError>>()?;
        self.history_mut(|history| history.change_notes(&put, &deleted))
    }

    /// Takes over the history an app kept itself, in one transaction: after a
    /// crash or an error, all of it is there or none. Doing it again changes
    /// nothing. Read the messages back with `history_messages` and compare
    /// them before you delete your copy. A message too large for history is
    /// left out.
    pub fn import_history(&self, import: HistoryImport) -> Result<(), MessagingError> {
        let import = history::HistoryImport {
            messages: converted(import.messages)?,
            removed: converted(import.removed)?,
            ephemeral: converted(import.ephemeral)?,
            notes: converted(import.notes)?,
        };
        self.history_mut(|history| history.import_messages(&import, now_ms()))
    }

    /// Replaces the list of chats that are ephemeral, of which history records
    /// nothing new. The client follows `set_ephemeral` and what contacts send.
    /// Call this when the app ends an ephemeral chat in another way, and after
    /// `import_state`, before you read events.
    pub fn set_ephemeral_history_chats(
        &self,
        chats: Vec<HistoryConversation>,
    ) -> Result<(), MessagingError> {
        let chats: Vec<Conversation> = converted(chats)?;
        self.history_mut(|history| history.set_ephemeral(&chats))
    }
}

/// Deletes the message history in `storage_dir` and nothing else, for an app
/// whose first import did not finish. Call it before `use_history`.
#[uniffi::export]
pub fn erase_message_history(storage_dir: String) -> Result<(), MessagingError> {
    Ok(Vault::erase_history(&PathBuf::from(storage_dir))?)
}

fn converted<T, U>(items: Vec<T>) -> Result<Vec<U>, MessagingError>
where
    U: TryFrom<T>,
    MessagingError: From<U::Error>,
{
    items.into_iter().map(|item| Ok(item.try_into()?)).collect()
}

impl From<history::HistoryNote> for HistoryNote {
    fn from(note: history::HistoryNote) -> Self {
        Self {
            conversation: note.conversation.into(),
            id: note.id,
            bytes: note.bytes,
        }
    }
}

impl TryFrom<HistoryNote> for history::HistoryNote {
    type Error = MessagingError;

    fn try_from(note: HistoryNote) -> Result<Self, MessagingError> {
        Ok(Self {
            conversation: note.conversation.try_into()?,
            id: note.id,
            bytes: note.bytes,
        })
    }
}

impl TryFrom<ImportedMessage> for history::ImportedMessage {
    type Error = MessagingError;

    fn try_from(imported: ImportedMessage) -> Result<Self, MessagingError> {
        let message: MessageRef = imported.message.try_into()?;
        Ok(Self {
            message,
            conversation: imported.conversation.try_into()?,
            mine: imported.mine,
            recorded_at_ms: imported.recorded_at_ms,
            sent_at_ms: imported.sent_at_ms,
            body: imported.body.try_into()?,
            reactions: converted(imported.reactions)?,
        })
    }
}

impl TryFrom<HistoryReaction> for history::Reaction {
    type Error = MessagingError;

    fn try_from(reaction: HistoryReaction) -> Result<Self, MessagingError> {
        Ok(Self {
            from: member(&reaction.from)?,
            mine: reaction.mine,
            emoji: reaction.emoji,
        })
    }
}

impl TryFrom<HistoryBody> for history::HistoryBody {
    type Error = MessagingError;

    fn try_from(body: HistoryBody) -> Result<Self, MessagingError> {
        Ok(match body {
            HistoryBody::Text {
                text,
                earlier,
                reply,
                link_preview,
                preview_image,
                attachments,
            } => Self::Text {
                text,
                earlier,
                reply: reply.map(|reply| history::Reply {
                    message_id: reply.message_id,
                    quote: reply.quote,
                }),
                link_preview: link_preview.map(Into::into),
                preview_image,
                attachments: attachments
                    .iter()
                    .map(Attachment::pointer)
                    .collect::<Result<_, _>>()?,
            },
            HistoryBody::Deleted => Self::Deleted,
            HistoryBody::Screenshot => Self::Screenshot,
            HistoryBody::RelaysShared { urls } => Self::RelaysShared(urls),
        })
    }
}
