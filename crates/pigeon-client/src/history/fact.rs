// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What history is made of. A fact is plaintext and stays in memory: it
//! implements no serialization trait, and `Debug` prints no content.

use pigeon_core::{MemberId, PersonId};
use sha2::{Digest, Sha256};

use super::key::HistoryKeyId;
use crate::attachment::Attachment;
use crate::event::LinkPreview;

const FACT_ID_DOMAIN: &[u8] = b"pigeon.history-fact.v1";
/// Message ids one [`Removed`] fact names, so it pads to 64 KiB.
pub(crate) const REMOVED_PER_FACT: usize = 4_000;

/// Names a fact the same way on every device that writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FactId(pub(crate) [u8; 16]);

impl FactId {
    fn of(kind: Kind, parts: &[&[u8]]) -> Self {
        let mut hash = Sha256::new();
        hash.update(FACT_ID_DOMAIN);
        hash.update([kind as u8]);
        for part in parts {
            hash.update((part.len() as u32).to_be_bytes());
            hash.update(part);
        }
        let mut id = [0; 16];
        id.copy_from_slice(&hash.finalize()[..16]);
        Self(id)
    }

    pub(crate) fn deletion_of(message: Self) -> Self {
        Self::of(Kind::Deletion, &[&message.0])
    }

    pub(crate) fn media_of(message: Self, index: u32) -> Self {
        Self::of(Kind::Media, &[&message.0, &index.to_be_bytes()])
    }

    pub(crate) fn read_up_to(conversation: &Conversation) -> Self {
        Self::of(Kind::ReadUpTo, &[&conversation.to_bytes()])
    }

    pub(crate) fn group_name(group: &[u8; 32]) -> Self {
        Self::of(Kind::GroupName, &[group])
    }

    pub(crate) fn contact(person: &PersonId, writer: &MemberId) -> Self {
        Self::of(
            Kind::Contact,
            &[&person_bytes(person), writer.as_bytes().as_slice()],
        )
    }
}

/// Part of every fact id, so a number is never reused.
#[derive(Clone, Copy)]
enum Kind {
    Message = 1,
    Edit = 2,
    Reaction = 3,
    Deletion = 4,
    Media = 5,
    ReadUpTo = 6,
    Contact = 7,
    GroupName = 8,
    Removed = 9,
    HistoryDeleted = 10,
}

/// A chat. A 1:1 chat is named by the person on the other side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Conversation {
    Direct(PersonId),
    Group([u8; 32]),
}

impl Conversation {
    pub(crate) fn to_bytes(self) -> Vec<u8> {
        match self {
            Self::Direct(person) => person_bytes(&person),
            Self::Group(id) => [&[3], id.as_slice()].concat(),
        }
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<Self> {
        match bytes.split_first()? {
            (3, id) => Some(Self::Group(id.try_into().ok()?)),
            _ => person_from(bytes).map(Self::Direct),
        }
    }
}

pub(crate) fn person_bytes(person: &PersonId) -> Vec<u8> {
    match person {
        PersonId::Account(id) => [&[1], id.as_slice()].concat(),
        PersonId::Device(member) => [&[2], member.as_bytes().as_slice()].concat(),
    }
}

pub(crate) fn person_from(bytes: &[u8]) -> Option<PersonId> {
    match bytes.split_first()? {
        (1, id) => Some(PersonId::Account(id.try_into().ok()?)),
        (2, id) => Some(PersonId::Device(MemberId::from_bytes(id).ok()?)),
        _ => None,
    }
}

/// Names one message. The sender is the device MLS authenticated, so an id
/// that another member copied names a different message. A 1:1 message is not
/// named by its chat: devices that name the person differently still agree on
/// the message.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MessageRef {
    pub(crate) group: Option<[u8; 32]>,
    pub(crate) sender: MemberId,
    pub(crate) id: String,
}

impl MessageRef {
    pub fn direct(sender: MemberId, id: &str) -> Self {
        Self {
            group: None,
            sender,
            id: id.to_owned(),
        }
    }

    pub fn group(group: [u8; 32], sender: MemberId, id: &str) -> Self {
        Self {
            group: Some(group),
            sender,
            id: id.to_owned(),
        }
    }

    pub fn sender(&self) -> &MemberId {
        &self.sender
    }

    /// The message id that events name. If a contact used one id for two
    /// messages, the later has an id of its own here.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The letter case of a message id does not count, as when sending again.
    pub(crate) fn fact_id(&self) -> FactId {
        FactId::of(
            Kind::Message,
            &[
                self.group.as_ref().map_or(&[], |id| id.as_slice()),
                self.sender.as_bytes(),
                self.id.to_ascii_uppercase().as_bytes(),
            ],
        )
    }
}

/// The message a message answers.
#[derive(Clone, PartialEq, Eq)]
pub struct Reply {
    /// The id of the message answered. Empty in a 1:1 chat, whose replies
    /// carry only a quote.
    pub message_id: String,
    pub quote: String,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply(..)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Content {
    Text {
        text: String,
        reply: Option<Reply>,
        link_preview: Option<LinkPreview>,
        preview_image: Option<u32>,
        attachments: Vec<Attachment>,
    },
    Screenshot,
    RelaysShared(Vec<String>),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MessageFact {
    pub(crate) reference: MessageRef,
    /// Whether one of this person's own devices sent it, so a later device
    /// can tell without knowing the earlier ones.
    pub(crate) mine: bool,
    /// Whose device the core said it is, in a group of persons.
    pub(crate) group_person: Option<PersonId>,
    pub(crate) conversation: Conversation,
    /// When the first of this person's devices got or sent it.
    pub(crate) recorded_at_ms: i64,
    /// The sender's claim, or 0. Nothing is decided by it.
    pub(crate) sent_at_ms: i64,
    pub(crate) content: Content,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct EditFact {
    pub(crate) target: MessageRef,
    pub(crate) from: MemberId,
    pub(crate) edit_id: String,
    pub(crate) recorded_at_ms: i64,
    pub(crate) text: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ReactionFact {
    pub(crate) target: MessageRef,
    pub(crate) from: MemberId,
    pub(crate) mine: bool,
    pub(crate) reaction_id: String,
    pub(crate) recorded_at_ms: i64,
    /// `None` takes the reaction back.
    pub(crate) emoji: Option<String>,
}

/// The sender deleted a message for everyone.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DeletionFact {
    pub(crate) target: MessageRef,
    pub(crate) from: MemberId,
    pub(crate) mine: bool,
    pub(crate) recorded_at_ms: i64,
    /// Where the message stood, once a device that held it says so.
    pub(crate) place: Option<Place>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) at_ms: i64,
    pub(crate) conversation: Conversation,
}

/// History's own sealed copy of one attachment.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MediaFact {
    pub(crate) target: MessageRef,
    pub(crate) index: u32,
    /// Names the copy's chunks and holds its key.
    pub(crate) copy: Attachment,
    /// A hash of the attachment it was made of. A copy from a client before
    /// 0.24.1 has none.
    pub(crate) original: Option<[u8; 32]>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ContactFact {
    pub(crate) person: PersonId,
    /// The device that wrote this, so each device changes only its own.
    pub(crate) writer: MemberId,
    pub(crate) updated_at_ms: i64,
    pub(crate) name: String,
    /// An encoded contact card, or empty for someone who is only blocked.
    pub(crate) card: Vec<u8>,
    pub(crate) blocked: bool,
    /// The directory and account that vouched for them. No higher trust is
    /// ever written.
    pub(crate) vouched: Option<(String, String)>,
    /// `person` is a device that proved to belong to that account.
    pub(crate) joined: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum HistoryFact {
    Message(MessageFact),
    Edit(EditFact),
    Reaction(ReactionFact),
    Deletion(DeletionFact),
    Media(MediaFact),
    ReadUpTo {
        conversation: Conversation,
        at_ms: i64,
    },
    Contact(ContactFact),
    GroupName {
        group: [u8; 32],
        updated_at_ms: i64,
        name: String,
    },
    /// Messages this person removed from their own history. It names each one
    /// instead of a time: a message that was still on its way when a chat was
    /// cleared must not vanish unseen.
    Removed(Vec<FactId>),
    /// This person deleted everything. `dead_keys` open nothing any more.
    HistoryDeleted {
        id: [u8; 16],
        at_ms: i64,
        dead_keys: Vec<HistoryKeyId>,
    },
}

/// Whether `from` may change what `sender` sent. Every check of an edit or a
/// deletion, live or imported, asks here. Both are devices MLS authenticated.
pub(crate) fn may_change(from: &MemberId, sender: &MemberId) -> bool {
    from == sender
}

impl HistoryFact {
    pub(crate) fn id(&self) -> FactId {
        match self {
            Self::Message(message) => message.reference.fact_id(),
            Self::Edit(edit) => change_id(Kind::Edit, &edit.target, &edit.from, &edit.edit_id),
            Self::Reaction(reaction) => change_id(
                Kind::Reaction,
                &reaction.target,
                &reaction.from,
                &reaction.reaction_id,
            ),
            Self::Deletion(deletion) => FactId::deletion_of(deletion.target.fact_id()),
            Self::Media(media) => FactId::media_of(media.target.fact_id(), media.index),
            Self::ReadUpTo { conversation, .. } => FactId::read_up_to(conversation),
            Self::Contact(contact) => FactId::contact(&contact.person, &contact.writer),
            Self::GroupName { group, .. } => FactId::group_name(group),
            Self::Removed(messages) => FactId::of(
                Kind::Removed,
                &messages
                    .iter()
                    .map(|id| id.0.as_slice())
                    .collect::<Vec<_>>(),
            ),
            Self::HistoryDeleted { id, .. } => FactId::of(Kind::HistoryDeleted, &[id]),
        }
    }

    /// The message this fact changes or adds to.
    pub(crate) fn target(&self) -> Option<&MessageRef> {
        match self {
            Self::Edit(edit) => Some(&edit.target),
            Self::Reaction(reaction) => Some(&reaction.target),
            Self::Deletion(deletion) => Some(&deletion.target),
            Self::Media(media) => Some(&media.target),
            _ => None,
        }
    }

    /// Where the fact shows in a chat.
    pub(crate) fn place(&self) -> Option<Place> {
        match self {
            Self::Message(message) => Some(Place {
                at_ms: message.recorded_at_ms,
                conversation: message.conversation,
            }),
            Self::Deletion(deletion) => deletion.place,
            _ => None,
        }
    }
}

fn change_id(kind: Kind, target: &MessageRef, from: &MemberId, id: &str) -> FactId {
    FactId::of(
        kind,
        &[
            &target.fact_id().0,
            from.as_bytes(),
            id.to_ascii_uppercase().as_bytes(),
        ],
    )
}

impl std::fmt::Debug for HistoryFact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self {
            Self::Message(_) => "Message",
            Self::Edit(_) => "Edit",
            Self::Reaction(_) => "Reaction",
            Self::Deletion(_) => "Deletion",
            Self::Media(_) => "Media",
            Self::ReadUpTo { .. } => "ReadUpTo",
            Self::Contact(_) => "Contact",
            Self::GroupName { .. } => "GroupName",
            Self::Removed(_) => "Removed",
            Self::HistoryDeleted { .. } => "HistoryDeleted",
        };
        write!(f, "{kind}({})", hex::encode(self.id().0))
    }
}
