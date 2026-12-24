// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How a fact is encoded before it is sealed. Nothing outside this module
//! turns a fact into bytes. Numbers are never reused: entries last for years.

use pigeon_core::MemberId;
use prost::Message;
use zeroize::Zeroizing;

use super::fact::{
    ContactFact, Content, Conversation, DeletionFact, EditFact, FactId, HistoryFact, MediaFact,
    MessageFact, MessageRef, Place, ReactionFact, Reply, person_from,
};
use super::key::HistoryKeyId;
use crate::attachment::Attachment;
use crate::client::device_code::person_bytes;
use crate::event::LinkPreview;

#[derive(Clone, PartialEq, Message)]
struct Fact {
    #[prost(oneof = "Body", tags = "1, 2, 3, 4, 5, 6, 7, 8, 9, 10")]
    body: Option<Body>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
enum Body {
    #[prost(message, tag = "1")]
    Message(WireMessage),
    #[prost(message, tag = "2")]
    Edit(Change),
    #[prost(message, tag = "3")]
    Reaction(Change),
    #[prost(message, tag = "4")]
    Deletion(Deletion),
    #[prost(message, tag = "5")]
    Media(Media),
    #[prost(message, tag = "6")]
    ReadUpTo(WirePlace),
    #[prost(message, tag = "7")]
    Contact(Contact),
    #[prost(message, tag = "8")]
    GroupName(GroupName),
    /// 16 bytes for each message.
    #[prost(bytes, tag = "9")]
    Removed(Vec<u8>),
    #[prost(message, tag = "10")]
    HistoryDeleted(HistoryDeleted),
}

#[derive(Clone, PartialEq, Message)]
struct Reference {
    /// Empty for a 1:1 message.
    #[prost(bytes, tag = "1")]
    group: Vec<u8>,
    #[prost(bytes, tag = "2")]
    sender: Vec<u8>,
    #[prost(string, tag = "3")]
    id: String,
}

#[derive(Clone, PartialEq, Message)]
struct WirePlace {
    #[prost(bytes, tag = "1")]
    conversation: Vec<u8>,
    #[prost(int64, tag = "2")]
    at_ms: i64,
}

#[derive(Clone, PartialEq, Message)]
struct WireMessage {
    #[prost(message, optional, tag = "1")]
    reference: Option<Reference>,
    #[prost(message, optional, tag = "2")]
    place: Option<WirePlace>,
    #[prost(int64, tag = "3")]
    sent_at_ms: i64,
    #[prost(bool, tag = "4")]
    mine: bool,
    #[prost(bytes, tag = "5")]
    group_person: Vec<u8>,
    #[prost(oneof = "WireContent", tags = "10, 11, 12")]
    content: Option<WireContent>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
enum WireContent {
    #[prost(message, tag = "10")]
    Text(Text),
    #[prost(bool, tag = "11")]
    Screenshot(bool),
    #[prost(message, tag = "12")]
    RelaysShared(Relays),
}

#[derive(Clone, PartialEq, Message)]
struct Relays {
    #[prost(string, repeated, tag = "1")]
    urls: Vec<String>,
}

#[derive(Clone, PartialEq, Message)]
struct Text {
    #[prost(string, tag = "1")]
    text: String,
    #[prost(message, optional, tag = "2")]
    reply: Option<WireReply>,
    #[prost(message, optional, tag = "3")]
    link_preview: Option<Preview>,
    #[prost(bytes = "vec", repeated, tag = "4")]
    attachments: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
struct WireReply {
    #[prost(string, tag = "1")]
    message_id: String,
    #[prost(string, tag = "2")]
    quote: String,
}

#[derive(Clone, PartialEq, Message)]
struct Preview {
    #[prost(string, tag = "1")]
    url: String,
    #[prost(string, tag = "2")]
    title: String,
    #[prost(string, tag = "3")]
    site_name: String,
    #[prost(string, tag = "4")]
    description: String,
    #[prost(uint32, optional, tag = "5")]
    image: Option<u32>,
}

/// An edit or a reaction. An absent `text` takes a reaction back.
#[derive(Clone, PartialEq, Message)]
struct Change {
    #[prost(message, optional, tag = "1")]
    target: Option<Reference>,
    #[prost(bytes, tag = "2")]
    from: Vec<u8>,
    #[prost(string, tag = "3")]
    id: String,
    #[prost(int64, tag = "4")]
    recorded_at_ms: i64,
    #[prost(string, optional, tag = "5")]
    text: Option<String>,
    /// Set for reactions only.
    #[prost(bool, tag = "6")]
    mine: bool,
}

#[derive(Clone, PartialEq, Message)]
struct Deletion {
    #[prost(message, optional, tag = "1")]
    target: Option<Reference>,
    #[prost(bytes, tag = "2")]
    from: Vec<u8>,
    #[prost(int64, tag = "3")]
    recorded_at_ms: i64,
    #[prost(message, optional, tag = "4")]
    place: Option<WirePlace>,
    #[prost(bool, tag = "5")]
    mine: bool,
}

#[derive(Clone, PartialEq, Message)]
struct Media {
    #[prost(message, optional, tag = "1")]
    target: Option<Reference>,
    #[prost(uint32, tag = "2")]
    index: u32,
    #[prost(bytes, tag = "3")]
    copy: Vec<u8>,
    #[prost(bytes, tag = "4")]
    original: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
struct Contact {
    #[prost(bytes, tag = "1")]
    person: Vec<u8>,
    #[prost(bytes, tag = "2")]
    writer: Vec<u8>,
    #[prost(int64, tag = "3")]
    updated_at_ms: i64,
    #[prost(string, tag = "4")]
    name: String,
    #[prost(bytes, tag = "5")]
    card: Vec<u8>,
    #[prost(bool, tag = "6")]
    blocked: bool,
    #[prost(message, optional, tag = "7")]
    vouched: Option<Vouched>,
    #[prost(bool, tag = "8")]
    joined: bool,
}

#[derive(Clone, PartialEq, Message)]
struct Vouched {
    #[prost(string, tag = "1")]
    directory: String,
    #[prost(string, tag = "2")]
    account: String,
}

#[derive(Clone, PartialEq, Message)]
struct GroupName {
    #[prost(bytes, tag = "1")]
    group: Vec<u8>,
    #[prost(int64, tag = "2")]
    updated_at_ms: i64,
    #[prost(string, tag = "3")]
    name: String,
}

#[derive(Clone, PartialEq, Message)]
struct HistoryDeleted {
    #[prost(bytes, tag = "1")]
    id: Vec<u8>,
    #[prost(int64, tag = "2")]
    at_ms: i64,
    #[prost(bytes = "vec", repeated, tag = "3")]
    dead_keys: Vec<Vec<u8>>,
}

impl HistoryFact {
    pub(crate) fn encode(&self) -> Zeroizing<Vec<u8>> {
        let body = match self {
            Self::Message(message) => Body::Message(WireMessage {
                reference: Some(message.reference.wire()),
                place: Some(WirePlace {
                    conversation: message.conversation.to_bytes(),
                    at_ms: message.recorded_at_ms,
                }),
                sent_at_ms: message.sent_at_ms,
                mine: message.mine,
                group_person: message
                    .group_person
                    .as_ref()
                    .map(person_bytes)
                    .unwrap_or_default(),
                content: Some(content_to_wire(&message.content)),
            }),
            Self::Edit(edit) => Body::Edit(Change {
                target: Some(edit.target.wire()),
                from: edit.from.as_bytes().to_vec(),
                id: edit.edit_id.clone(),
                recorded_at_ms: edit.recorded_at_ms,
                text: Some(edit.text.clone()),
                mine: false,
            }),
            Self::Reaction(reaction) => Body::Reaction(Change {
                target: Some(reaction.target.wire()),
                from: reaction.from.as_bytes().to_vec(),
                id: reaction.reaction_id.clone(),
                recorded_at_ms: reaction.recorded_at_ms,
                text: reaction.emoji.clone(),
                mine: reaction.mine,
            }),
            Self::Deletion(deletion) => Body::Deletion(Deletion {
                target: Some(deletion.target.wire()),
                from: deletion.from.as_bytes().to_vec(),
                recorded_at_ms: deletion.recorded_at_ms,
                mine: deletion.mine,
                place: deletion.place.map(|place| WirePlace {
                    conversation: place.conversation.to_bytes(),
                    at_ms: place.at_ms,
                }),
            }),
            Self::Media(media) => Body::Media(Media {
                target: Some(media.target.wire()),
                index: media.index,
                copy: media.copy.to_bytes(),
                original: media.original.map_or(vec![], Vec::from),
            }),
            Self::ReadUpTo {
                conversation,
                at_ms,
            } => Body::ReadUpTo(WirePlace {
                conversation: conversation.to_bytes(),
                at_ms: *at_ms,
            }),
            Self::Contact(contact) => Body::Contact(Contact {
                person: person_bytes(&contact.person),
                writer: contact.writer.as_bytes().to_vec(),
                updated_at_ms: contact.updated_at_ms,
                name: contact.name.clone(),
                card: contact.card.clone(),
                blocked: contact.blocked,
                vouched: contact
                    .vouched
                    .clone()
                    .map(|(directory, account)| Vouched { directory, account }),
                joined: contact.joined,
            }),
            Self::GroupName {
                group,
                updated_at_ms,
                name,
            } => Body::GroupName(GroupName {
                group: group.to_vec(),
                updated_at_ms: *updated_at_ms,
                name: name.clone(),
            }),
            Self::Removed(messages) => {
                Body::Removed(messages.iter().flat_map(|message| message.0).collect())
            }
            Self::HistoryDeleted {
                id,
                at_ms,
                dead_keys,
            } => Body::HistoryDeleted(HistoryDeleted {
                id: id.to_vec(),
                at_ms: *at_ms,
                dead_keys: dead_keys.iter().map(|key| key.0.to_vec()).collect(),
            }),
        };
        Zeroizing::new(Fact { body: Some(body) }.encode_to_vec())
    }

    /// `None` for bytes this version does not understand.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        Some(match Fact::decode(bytes).ok()?.body? {
            Body::Message(message) => {
                let place = message.place?;
                Self::Message(MessageFact {
                    reference: MessageRef::from_wire(message.reference?)?,
                    conversation: Conversation::from_bytes(&place.conversation)?,
                    recorded_at_ms: place.at_ms,
                    sent_at_ms: message.sent_at_ms,
                    mine: message.mine,
                    group_person: person_from(&message.group_person),
                    content: content_from_wire(message.content?)?,
                })
            }
            Body::Edit(edit) => Self::Edit(EditFact {
                target: MessageRef::from_wire(edit.target?)?,
                from: member(&edit.from)?,
                edit_id: edit.id,
                recorded_at_ms: edit.recorded_at_ms,
                text: edit.text?,
            }),
            Body::Reaction(reaction) => Self::Reaction(ReactionFact {
                target: MessageRef::from_wire(reaction.target?)?,
                from: member(&reaction.from)?,
                reaction_id: reaction.id,
                recorded_at_ms: reaction.recorded_at_ms,
                emoji: reaction.text,
                mine: reaction.mine,
            }),
            Body::Deletion(deletion) => Self::Deletion(DeletionFact {
                target: MessageRef::from_wire(deletion.target?)?,
                from: member(&deletion.from)?,
                recorded_at_ms: deletion.recorded_at_ms,
                mine: deletion.mine,
                place: match deletion.place {
                    Some(place) => Some(Place {
                        at_ms: place.at_ms,
                        conversation: Conversation::from_bytes(&place.conversation)?,
                    }),
                    None => None,
                },
            }),
            Body::Media(media) => Self::Media(MediaFact {
                target: MessageRef::from_wire(media.target?)?,
                index: media.index,
                copy: Attachment::from_bytes(&media.copy).ok()?,
                original: media.original.try_into().ok(),
            }),
            Body::ReadUpTo(read) => Self::ReadUpTo {
                conversation: Conversation::from_bytes(&read.conversation)?,
                at_ms: read.at_ms,
            },
            Body::Contact(contact) => Self::Contact(ContactFact {
                person: person_from(&contact.person)?,
                writer: member(&contact.writer)?,
                updated_at_ms: contact.updated_at_ms,
                name: contact.name,
                card: contact.card,
                blocked: contact.blocked,
                vouched: contact
                    .vouched
                    .map(|vouched| (vouched.directory, vouched.account)),
                joined: contact.joined,
            }),
            Body::GroupName(group) => Self::GroupName {
                group: group.group.try_into().ok()?,
                updated_at_ms: group.updated_at_ms,
                name: group.name,
            },
            Body::Removed(messages) => {
                let (ids, rest) = messages.as_chunks::<16>();
                if !rest.is_empty() {
                    return None;
                }
                Self::Removed(ids.iter().copied().map(FactId).collect())
            }
            Body::HistoryDeleted(deleted) => Self::HistoryDeleted {
                id: deleted.id.try_into().ok()?,
                at_ms: deleted.at_ms,
                dead_keys: deleted
                    .dead_keys
                    .into_iter()
                    .map(|id| id.try_into().ok().map(HistoryKeyId))
                    .collect::<Option<_>>()?,
            },
        })
    }
}

impl MessageRef {
    fn wire(&self) -> Reference {
        Reference {
            group: self.group.map(Vec::from).unwrap_or_default(),
            sender: self.sender.as_bytes().to_vec(),
            id: self.id.clone(),
        }
    }

    fn from_wire(wire: Reference) -> Option<Self> {
        Some(Self {
            group: match wire.group.as_slice() {
                [] => None,
                id => Some(id.try_into().ok()?),
            },
            sender: member(&wire.sender)?,
            id: wire.id,
        })
    }
}

fn member(bytes: &[u8]) -> Option<MemberId> {
    MemberId::from_bytes(bytes).ok()
}

fn content_to_wire(content: &Content) -> WireContent {
    match content {
        Content::Text {
            text,
            reply,
            link_preview,
            preview_image,
            attachments,
        } => WireContent::Text(Text {
            text: text.clone(),
            reply: reply.clone().map(|reply| WireReply {
                message_id: reply.message_id,
                quote: reply.quote,
            }),
            link_preview: link_preview.clone().map(|preview| Preview {
                url: preview.url,
                title: preview.title,
                site_name: preview.site_name,
                description: preview.description,
                image: *preview_image,
            }),
            attachments: attachments.iter().map(Attachment::to_bytes).collect(),
        }),
        Content::Screenshot => WireContent::Screenshot(true),
        Content::RelaysShared(urls) => WireContent::RelaysShared(Relays { urls: urls.clone() }),
    }
}

fn content_from_wire(content: WireContent) -> Option<Content> {
    Some(match content {
        WireContent::Text(text) => Content::Text {
            text: text.text,
            reply: text.reply.map(|reply| Reply {
                message_id: reply.message_id,
                quote: reply.quote,
            }),
            preview_image: text.link_preview.as_ref().and_then(|preview| preview.image),
            link_preview: text.link_preview.map(|preview| LinkPreview {
                url: preview.url,
                title: preview.title,
                site_name: preview.site_name,
                description: preview.description,
            }),
            attachments: text
                .attachments
                .iter()
                .map(|bytes| Attachment::from_bytes(bytes).ok())
                .collect::<Option<_>>()?,
        },
        WireContent::Screenshot(_) => Content::Screenshot,
        WireContent::RelaysShared(relays) => Content::RelaysShared(relays.urls),
    })
}
