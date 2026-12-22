// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What history keeps of a core event or of a command that sends something.

use pigeon_core::{wire_proto as proto, MemberId, PersonId};

use super::events::attachments;
use super::group::member_hex;
use crate::card;
use crate::event::LinkPreview;
use crate::history::record::Observed;
use crate::history::{Content, Conversation, Reply};

/// The chat with a contact. Every 1:1 conversation is named here, so this is
/// the one place that changes when a chat is with a person's account.
pub(super) fn direct_conversation(contact: MemberId) -> Conversation {
    Conversation::Direct(PersonId::Device(contact))
}

pub(super) fn group(id: &[u8]) -> Option<Conversation> {
    id.try_into().ok().map(Conversation::Group)
}

impl Observed {
    pub(super) fn direct_sender(&self) -> Option<&MemberId> {
        match self {
            Self::Message {
                conversation: Conversation::Direct(_),
                from,
                ..
            }
            | Self::Edit {
                conversation: Conversation::Direct(_),
                from,
                ..
            }
            | Self::Deletion {
                conversation: Conversation::Direct(_),
                from,
                ..
            }
            | Self::Reaction {
                conversation: Conversation::Direct(_),
                from,
                ..
            } => Some(from),
            _ => None,
        }
    }
}

pub(super) fn observed(body: &proto::app_event::Body) -> Option<Observed> {
    use proto::app_event::Body;
    match body {
        Body::DirectApplicationReceived(received) => {
            let sender = MemberId::from_bytes(&received.sender_member_id).ok()?;
            direct(sender, sender, received.application.as_ref()?)
        }
        Body::GroupMessageReceived(message) => Some(Observed::Message {
            conversation: group(&message.group_id)?,
            from: member(&message.sender_identity)?,
            id: message.message_id.clone(),
            sent_at_ms: 0,
            content: Content::Text {
                text: text(&message.body),
                reply: (!message.reply_to_message_id.is_empty()).then(|| Reply {
                    message_id: message.reply_to_message_id.clone(),
                    quote: String::new(),
                }),
                preview_image: preview_image(&message.link_preview),
                link_preview: message.link_preview.clone().map(LinkPreview::from_wire),
                attachments: attachments(&message.attachments),
            },
        }),
        Body::GroupMessageEdited(edit) => Some(Observed::Edit {
            conversation: group(&edit.group_id)?,
            from: member(&edit.sender_identity)?,
            edit_id: edit.message_id.clone(),
            message_id: edit.target_message_id.clone(),
            text: text(&edit.body),
        }),
        Body::GroupMessageDeleted(deletion) => Some(Observed::Deletion {
            conversation: group(&deletion.group_id)?,
            from: member(&deletion.sender_identity)?,
            message_id: deletion.target_message_id.clone(),
        }),
        Body::GroupReactionReceived(reaction) => Some(Observed::Reaction {
            conversation: group(&reaction.group_id)?,
            from: member(&reaction.sender_identity)?,
            reaction_id: reaction.message_id.clone(),
            message_id: reaction.target_message_id.clone(),
            emoji: (!reaction.reaction.is_empty())
                .then(|| card::sanitize_message(&reaction.reaction)),
        }),
        Body::GroupCreated(created) => group_name(&created.group_id, &created.name),
        Body::GroupPolicyChanged(changed)
            if changed.kind() == proto::GroupPolicyChangeKind::NameChanged =>
        {
            group_name(&changed.group_id, &changed.name)
        }
        _ => None,
    }
}

/// A 1:1 application that `from` sent in the chat with `contact`.
pub(super) fn direct(
    contact: MemberId,
    from: MemberId,
    application: &proto::DirectApplication,
) -> Option<Observed> {
    use proto::direct_application::Body;
    let conversation = direct_conversation(contact);
    let id = application.application_id.clone();
    let message = |sent_at_ms, content| Observed::Message {
        conversation,
        from,
        id: id.clone(),
        sent_at_ms,
        content,
    };
    Some(match application.body.as_ref()? {
        Body::Message(sent) => message(
            sent.sender_timestamp_ms,
            Content::Text {
                text: card::sanitize_message(&sent.text),
                reply: (!sent.reply_snippet.is_empty()).then(|| Reply {
                    message_id: String::new(),
                    quote: card::sanitize_message(&sent.reply_snippet),
                }),
                preview_image: preview_image(&sent.link_preview),
                link_preview: sent.link_preview.clone().map(LinkPreview::from_wire),
                attachments: attachments(&sent.attachments),
            },
        ),
        Body::ScreenshotNotice(_) => message(0, Content::Screenshot),
        Body::RelayRecommendation(shared) => message(
            0,
            Content::RelaysShared(
                shared
                    .relay_urls
                    .iter()
                    .filter(|url| card::is_valid_relay_url(url))
                    .cloned()
                    .collect(),
            ),
        ),
        Body::Edit(edit) => Observed::Edit {
            conversation,
            from,
            edit_id: id,
            message_id: edit.message_id.clone(),
            text: card::sanitize_message(&edit.text),
        },
        Body::Deletion(deletion) => Observed::Deletion {
            conversation,
            from,
            message_id: deletion.message_id.clone(),
        },
        Body::Reaction(reaction) => Observed::Reaction {
            conversation,
            from,
            reaction_id: id,
            message_id: reaction.message_id.clone(),
            emoji: reaction.emoji.as_deref().map(card::sanitize_message),
        },
        Body::EphemeralState(state) => Observed::Ephemeral {
            conversation,
            on: state.enabled,
        },
        _ => return None,
    })
}

fn group_name(id: &[u8], name: &str) -> Option<Observed> {
    Some(Observed::GroupName {
        group: id.try_into().ok()?,
        name: card::sanitize_name(name),
    })
}

fn preview_image(preview: &Option<proto::LinkPreview>) -> Option<u32> {
    preview.as_ref()?.image_attachment_index
}

pub(super) fn text(body: &[u8]) -> String {
    card::sanitize_message(&String::from_utf8_lossy(body))
}

/// The member a group event names by root key.
fn member(identity: &[u8]) -> Option<MemberId> {
    MemberId::from_bytes(&hex::decode(member_hex(identity)?).ok()?).ok()
}
