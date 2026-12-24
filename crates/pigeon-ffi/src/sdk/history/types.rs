// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a host reads from history. These hold plaintext: keep them in memory.

use pigeon_client::history::{self, Conversation, MessageRef, Position};
use pigeon_core::{MemberId, PersonId};

use crate::sdk::{Attachment, LinkPreview, MessagingError};

/// Someone in history. Ids are lowercase hex.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum HistoryPerson {
    Device { member_id: String },
    Account { account_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum HistoryConversation {
    Direct { person: HistoryPerson },
    Group { group_id: String },
}

/// Names one message. In a 1:1 chat `group_id` is absent.
#[derive(Clone, Debug, PartialEq, Eq, Hash, uniffi::Record)]
pub struct HistoryMessageRef {
    pub group_id: Option<String>,
    /// The member id of the device that sent it.
    pub sender: String,
    pub message_id: String,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryMessage {
    pub message: HistoryMessageRef,
    pub conversation: HistoryConversation,
    /// Whether this user sent it, from any of their devices.
    pub mine: bool,
    /// When the first of the user's devices sent or received it.
    pub recorded_at_ms: i64,
    /// What the sender says. 0 when they did not, as in groups.
    pub sent_at_ms: i64,
    pub body: HistoryBody,
    /// The current reaction of each device that has one.
    pub reactions: Vec<HistoryReaction>,
    pub origin: HistoryOrigin,
    /// Pass it as `before` to read the messages before this one.
    pub position: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryBody {
    Text {
        text: String,
        /// What it said before each edit, oldest first.
        earlier: Vec<String>,
        reply: Option<HistoryReply>,
        link_preview: Option<LinkPreview>,
        /// Which of `attachments` holds the preview's image.
        preview_image: Option<u32>,
        attachments: Vec<Attachment>,
    },
    /// The sender deleted it for everyone.
    Deleted,
    /// The sender took a screenshot of the chat.
    Screenshot,
    RelaysShared {
        urls: Vec<String>,
    },
}

/// The message a message answers.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryReply {
    /// Empty in a 1:1 chat, whose replies carry only a quote.
    pub message_id: String,
    pub quote: String,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryReaction {
    /// The member id of the device that sent it.
    pub from: String,
    pub mine: bool,
    pub emoji: String,
}

/// Where this device got a message.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryOrigin {
    /// It was sent or received here.
    ThisDevice,
    /// It was in the shared store, put there by another of the user's devices.
    Store,
    /// Another device handed it over.
    Device { member_id: String },
}

#[derive(Clone, uniffi::Record)]
pub struct HistorySearchPage {
    /// Newest first.
    pub messages: Vec<HistoryMessage>,
    /// Pass it as `before` to search older messages. Absent once all were
    /// searched.
    pub next: Option<Vec<u8>>,
}

/// Someone this user talked to, as their devices knew them.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryContact {
    pub person: HistoryPerson,
    pub name: String,
    /// An encoded contact card, or empty for someone who is only blocked.
    pub card: Vec<u8>,
    pub blocked: bool,
    /// The directory that vouched for them, and their account there. History
    /// never says that someone was verified in person.
    pub vouched_directory: Option<String>,
    pub vouched_account: Option<String>,
}

/// How one `sync_history` went. Whatever `state` says, messages keep arriving
/// and this device keeps its history.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct HistorySync {
    /// Entries taken in, among them edits and deletions.
    pub imported: u64,
    /// Entries that did not open, or that claimed to change someone else's
    /// message.
    pub refused: u64,
    /// The store has more to give: sync again now.
    pub more: bool,
    pub state: HistorySyncState,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum HistorySyncState {
    /// This device and the store hold the same, unless `more` is set.
    Current,
    /// The store holds messages whose key has not reached this device, as
    /// while iCloud Keychain is off. Until it does, the user sees only
    /// messages that this device gets itself.
    WaitingForKeys,
    /// The key store cannot be read while the device is locked. Sync again
    /// after it is unlocked.
    Locked,
    /// Nobody is signed in to the store, so nothing is shared.
    SignedOut,
    /// The store belongs to another account than before. Nothing is shared
    /// until `restart_history_store`. Ask the user first, because it uploads
    /// this device's history to that account.
    OtherAccount,
    /// The user deleted the history from the store, such as in the system's
    /// settings. Nothing is shared until `restart_history_store`. Ask the user
    /// first.
    Erased,
    /// The store has no room. Sync again after the user made some.
    Full,
    /// The store asks for a pause.
    Busy { retry_after_ms: u64 },
    /// The store could not be reached or did not take everything.
    Unavailable { message: String },
}

impl From<history::HistorySync> for HistorySync {
    fn from(done: history::HistorySync) -> Self {
        Self {
            imported: done.imported as u64,
            refused: done.refused as u64,
            more: done.more,
            state: if done.waiting_for_keys {
                HistorySyncState::WaitingForKeys
            } else {
                HistorySyncState::Current
            },
        }
    }
}

/// `None` for an error of this device itself.
pub(super) fn stopped_by_store(error: &history::HistoryError) -> Option<HistorySync> {
    use history::{HistoryError, HistoryStoreError};
    let state = match error {
        HistoryError::OtherOwner => HistorySyncState::OtherAccount,
        HistoryError::Store(error) => match error {
            HistoryStoreError::Full => HistorySyncState::Full,
            HistoryStoreError::KeysUnavailable => HistorySyncState::Locked,
            HistoryStoreError::SignedOut => HistorySyncState::SignedOut,
            HistoryStoreError::Erased => HistorySyncState::Erased,
            HistoryStoreError::Busy { retry_after_ms } => HistorySyncState::Busy {
                retry_after_ms: *retry_after_ms,
            },
            HistoryStoreError::Unavailable(message) => HistorySyncState::Unavailable {
                message: message.clone(),
            },
        },
        _ => return None,
    };
    Some(HistorySync {
        imported: 0,
        refused: 0,
        more: false,
        state,
    })
}

fn invalid(what: &str) -> MessagingError {
    MessagingError::Invalid {
        message: format!("that is not a {what}"),
    }
}

pub(super) fn id32(id: &str, what: &str) -> Result<[u8; 32], MessagingError> {
    hex::decode(id)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| invalid(what))
}

pub(super) fn member(id: &str) -> Result<MemberId, MessagingError> {
    hex::decode(id)
        .ok()
        .and_then(|bytes| MemberId::from_bytes(&bytes).ok())
        .ok_or_else(|| invalid("member id"))
}

fn member_hex(member: &MemberId) -> String {
    hex::encode(member.as_bytes())
}

pub(super) fn position(bytes: Option<Vec<u8>>) -> Result<Option<Position>, MessagingError> {
    bytes
        .map(|bytes| Position::from_bytes(&bytes).ok_or_else(|| invalid("position in a chat")))
        .transpose()
}

impl From<PersonId> for HistoryPerson {
    fn from(person: PersonId) -> Self {
        match person {
            PersonId::Device(member) => Self::Device {
                member_id: member_hex(&member),
            },
            PersonId::Account(account) => Self::Account {
                account_id: hex::encode(account),
            },
        }
    }
}

impl From<Conversation> for HistoryConversation {
    fn from(conversation: Conversation) -> Self {
        match conversation {
            Conversation::Direct(person) => Self::Direct {
                person: person.into(),
            },
            Conversation::Group(group) => Self::Group {
                group_id: hex::encode(group),
            },
        }
    }
}

impl TryFrom<HistoryConversation> for Conversation {
    type Error = MessagingError;

    fn try_from(conversation: HistoryConversation) -> Result<Self, MessagingError> {
        Ok(match conversation {
            HistoryConversation::Direct {
                person: HistoryPerson::Device { member_id },
            } => Self::Direct(PersonId::Device(member(&member_id)?)),
            HistoryConversation::Direct {
                person: HistoryPerson::Account { account_id },
            } => Self::Direct(PersonId::Account(id32(&account_id, "account id")?)),
            HistoryConversation::Group { group_id } => Self::Group(id32(&group_id, "group id")?),
        })
    }
}

impl TryFrom<HistoryMessageRef> for MessageRef {
    type Error = MessagingError;

    fn try_from(message: HistoryMessageRef) -> Result<Self, MessagingError> {
        let sender = member(&message.sender)?;
        Ok(match message.group_id {
            None => Self::direct(sender, &message.message_id),
            Some(group) => Self::group(id32(&group, "group id")?, sender, &message.message_id),
        })
    }
}

impl From<history::HistoryMessage> for HistoryMessage {
    fn from(message: history::HistoryMessage) -> Self {
        Self {
            position: message.position().to_bytes(),
            message: HistoryMessageRef {
                group_id: match message.conversation {
                    Conversation::Group(group) => Some(hex::encode(group)),
                    Conversation::Direct(_) => None,
                },
                sender: member_hex(message.message.sender()),
                message_id: message.message.id().to_owned(),
            },
            conversation: message.conversation.into(),
            mine: message.mine,
            recorded_at_ms: message.recorded_at_ms,
            sent_at_ms: message.sent_at_ms,
            body: message.body.into(),
            reactions: message
                .reactions
                .into_iter()
                .map(|reaction| HistoryReaction {
                    from: member_hex(&reaction.from),
                    mine: reaction.mine,
                    emoji: reaction.emoji,
                })
                .collect(),
            origin: match message.origin {
                history::HistoryOrigin::ThisDevice => HistoryOrigin::ThisDevice,
                history::HistoryOrigin::Store => HistoryOrigin::Store,
                history::HistoryOrigin::Device(member) => HistoryOrigin::Device {
                    member_id: member_hex(&member),
                },
            },
        }
    }
}

impl From<history::HistoryBody> for HistoryBody {
    fn from(body: history::HistoryBody) -> Self {
        match body {
            history::HistoryBody::Text {
                text,
                earlier,
                reply,
                link_preview,
                preview_image,
                attachments,
            } => Self::Text {
                text,
                earlier,
                reply: reply.map(|reply| HistoryReply {
                    message_id: reply.message_id,
                    quote: reply.quote,
                }),
                link_preview: link_preview.map(Into::into),
                preview_image,
                attachments: attachments.into_iter().map(Into::into).collect(),
            },
            history::HistoryBody::Deleted => Self::Deleted,
            history::HistoryBody::Screenshot => Self::Screenshot,
            history::HistoryBody::RelaysShared(urls) => Self::RelaysShared { urls },
        }
    }
}

impl From<history::SearchPage> for HistorySearchPage {
    fn from(page: history::SearchPage) -> Self {
        Self {
            messages: page.messages.into_iter().map(Into::into).collect(),
            next: page.next.map(Position::to_bytes),
        }
    }
}

impl From<history::HistoryContact> for HistoryContact {
    fn from(contact: history::HistoryContact) -> Self {
        let (vouched_directory, vouched_account) = contact.vouched.unzip();
        Self {
            person: contact.person.into(),
            name: contact.name,
            card: contact.card,
            blocked: contact.blocked,
            vouched_directory,
            vouched_account,
        }
    }
}
