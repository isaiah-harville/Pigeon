// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What history keeps of a core event or of a command that sends something.

use pigeon_core::{wire_proto as proto, Error as CoreError, MemberId, PersonId};

use super::content::{quote, shareable_relays, shown_reaction};
use super::events::attachments;
use super::group::member_hex;
use super::group_devices::Members;
use super::now_ms;
use super::person_events::person_named;
use crate::card;
use crate::event::LinkPreview;
use crate::history::record::{Author, Observed};
use crate::history::{Content, Conversation, Reply};

pub(super) fn group(id: &[u8]) -> Option<Conversation> {
    id.try_into().ok().map(Conversation::Group)
}

impl Observed {
    /// Who sent it in a 1:1 chat, when it was not this user.
    pub(super) fn direct_sender(&self) -> Option<&MemberId> {
        match self {
            Self::Message {
                conversation: Conversation::Direct(_),
                by,
                ..
            }
            | Self::Edit {
                conversation: Conversation::Direct(_),
                by,
                ..
            }
            | Self::Deletion {
                conversation: Conversation::Direct(_),
                by,
                ..
            }
            | Self::Reaction {
                conversation: Conversation::Direct(_),
                by,
                ..
            } => (!by.is_me).then_some(&by.device),
            _ => None,
        }
    }
}

pub(super) fn observed(body: &proto::app_event::Body, me: &Members) -> Option<Observed> {
    use proto::app_event::Body;
    match body {
        Body::DirectApplicationReceived(received) => {
            let device = MemberId::from_bytes(&received.sender_member_id).ok()?;
            let application = received.application.as_ref()?;
            if let Some(with) = person_named(&received.conversation_id) {
                let by = Author {
                    device,
                    is_me: true,
                    group_person: None,
                };
                return direct(with, by, application);
            }
            let with = match received.sender_person_id.as_slice().try_into() {
                Ok(person) => PersonId::Account(person),
                Err(_) => PersonId::Device(device),
            };
            let by = Author {
                device,
                is_me: false,
                group_person: None,
            };
            direct(with, by, application)
        }
        Body::GroupMessageReceived(message) => Some(Observed::Message {
            conversation: group(&message.group_id)?,
            by: member(&message.sender_identity, &message.sender_person_id, me)?,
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
            by: member(&edit.sender_identity, &edit.sender_person_id, me)?,
            edit_id: edit.message_id.clone(),
            message_id: edit.target_message_id.clone(),
            text: text(&edit.body),
        }),
        Body::GroupMessageDeleted(deletion) => Some(Observed::Deletion {
            conversation: group(&deletion.group_id)?,
            by: member(&deletion.sender_identity, &deletion.sender_person_id, me)?,
            message_id: deletion.target_message_id.clone(),
        }),
        Body::GroupReactionReceived(reaction) => Some(Observed::Reaction {
            conversation: group(&reaction.group_id)?,
            by: member(&reaction.sender_identity, &reaction.sender_person_id, me)?,
            reaction_id: reaction.message_id.clone(),
            message_id: reaction.target_message_id.clone(),
            emoji: shown_reaction(&reaction.reaction),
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

/// Who a command that writes to a person writes to.
pub(super) fn recipient(send: &proto::SendToPerson) -> Result<Option<PersonId>, CoreError> {
    use proto::send_to_person::To;
    Ok(match &send.to {
        Some(To::PersonId(id)) => id.as_slice().try_into().ok().map(PersonId::Account),
        Some(To::MemberId(member)) => Some(PersonId::Device(MemberId::from_bytes(member)?)),
        None => None,
    })
}

/// A 1:1 application that `by` sent in the chat with `with`.
pub(super) fn direct(
    with: PersonId,
    by: Author,
    application: &proto::DirectApplication,
) -> Option<Observed> {
    use proto::direct_application::Body;
    let conversation = Conversation::Direct(with);
    let id = application.application_id.clone();
    let message = |sent_at_ms, content| Observed::Message {
        conversation,
        by,
        id: id.clone(),
        sent_at_ms,
        content,
    };
    Some(match application.body.as_ref()? {
        Body::Message(sent) => message(
            sent.sender_timestamp_ms.min(now_ms()),
            Content::Text {
                text: card::sanitize_message(&sent.text),
                reply: quote(&sent.reply_snippet).map(|quote| Reply {
                    message_id: String::new(),
                    quote,
                }),
                preview_image: preview_image(&sent.link_preview),
                link_preview: sent.link_preview.clone().map(LinkPreview::from_wire),
                attachments: attachments(&sent.attachments),
            },
        ),
        Body::ScreenshotNotice(_) => message(0, Content::Screenshot),
        Body::RelayRecommendation(shared) => message(
            0,
            Content::RelaysShared(shareable_relays(shared.relay_urls.clone())?),
        ),
        Body::Edit(edit) => Observed::Edit {
            conversation,
            by,
            edit_id: id,
            message_id: edit.message_id.clone(),
            text: card::sanitize_message(&edit.text),
        },
        Body::Deletion(deletion) => Observed::Deletion {
            conversation,
            by,
            message_id: deletion.message_id.clone(),
        },
        Body::Reaction(reaction) => Observed::Reaction {
            conversation,
            by,
            reaction_id: id,
            message_id: reaction.message_id.clone(),
            emoji: reaction.emoji.as_deref().and_then(shown_reaction),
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

/// The member a group event names by root key, and the person it says they are.
fn member(identity: &[u8], person: &[u8], me: &Members) -> Option<Author> {
    let device = MemberId::from_bytes(&hex::decode(member_hex(identity)?).ok()?).ok()?;
    Some(Author {
        device,
        is_me: me.is_me(identity, person),
        group_person: PersonId::from_bytes(person).ok(),
    })
}
