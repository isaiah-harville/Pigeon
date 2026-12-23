// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Edits, deletes for everyone, read receipts, and typing, in 1:1 chats and
//! groups (ADR 0014). Each is an MLS application message from its sender.
//! A host that keeps its own history checks with [`crate::change::check`]
//! before offering an edit or a delete, and before applying a received one.
//! History the client keeps ([`crate::history`]) is checked here.

use pigeon_core::{wire_proto as proto, MemberId, MessageChange, MAX_GROUP_APPLICATION_BYTES};

use super::events::Reading;
use super::group::member_hex;
use super::send::{message_body, message_id as chosen_id, retry_key};
use super::{new_uuid, now_ms, Client, ClientError, Contact, Relationship};
use crate::card;
use crate::change::MAX_READ_RECEIPT_IDS;
use crate::event::{ContactRef, EventBody};

impl Client {
    /// Replaces the text of this user's message `message_id` to `contact`
    /// and returns the edit's id. The host checks the edit first with
    /// [`crate::change::check`]: the text may be empty only when the message
    /// has attachments, which only the host knows. `id`, a UUID, becomes the
    /// edit's id, as for [`Client::send_message`].
    pub fn edit_text(
        &mut self,
        contact: &Contact,
        message_id: &str,
        text: &str,
        id: Option<&str>,
    ) -> Result<String, ClientError> {
        let text = message_body(text, pigeon_core::MAX_DIRECT_MESSAGE_BYTES, true)?;
        let change = MessageChange::Edit {
            empty_text: text.is_empty(),
        };
        self.check_own_direct_change(contact.member()?, message_id, change)?;
        self.send_application(
            contact,
            id,
            proto::direct_application::Body::Edit(proto::DirectEdit {
                message_id: message_id.to_owned(),
                text: text.to_owned(),
            }),
        )
    }

    /// Deletes this user's message `message_id` to `contact` for everyone
    /// and returns the deletion's id.
    pub fn delete_for_everyone(
        &mut self,
        contact: &Contact,
        message_id: &str,
    ) -> Result<String, ClientError> {
        self.check_own_direct_change(contact.member()?, message_id, MessageChange::Delete)?;
        self.send_application(
            contact,
            None,
            proto::direct_application::Body::Deletion(proto::DirectDeletion {
                message_id: message_id.to_owned(),
            }),
        )
    }

    /// Tells `contact` that this user displayed their messages, in receipts
    /// of at most [`MAX_READ_RECEIPT_IDS`] ids. A host sends one batch for
    /// everything displayed since the last, only when read receipts are on
    /// for the chat.
    pub fn mark_read(
        &mut self,
        contact: &Contact,
        message_ids: &[String],
    ) -> Result<(), ClientError> {
        for batch in message_ids.chunks(MAX_READ_RECEIPT_IDS) {
            self.send_application(
                contact,
                None,
                proto::direct_application::Body::ReadReceipt(proto::DirectReadReceipt {
                    message_ids: batch.to_vec(),
                }),
            )?;
        }
        self.note_direct_read(contact.member()?, message_ids)
    }

    /// Tells `contact` this user started or stopped typing. It travels only
    /// to their open relay connections and is never stored.
    pub fn set_typing(&mut self, contact: &Contact, typing: bool) -> Result<(), ClientError> {
        self.send_application(
            contact,
            None,
            proto::direct_application::Body::Typing(proto::DirectTyping { typing }),
        )
        .map(drop)
    }

    /// Sends `body` to an accepted contact, once per `id`.
    pub(super) fn send_application(
        &mut self,
        contact: &Contact,
        id: Option<&str>,
        body: proto::direct_application::Body,
    ) -> Result<String, ClientError> {
        let current = self
            .find_by_member(&contact.member()?)
            .cloned()
            .ok_or_else(|| ClientError::UnknownContact(contact.name.clone()))?;
        if current.relationship != Relationship::Contact {
            return Err(ClientError::NotAllowed(
                "only a message request can go to someone who has not accepted you as a contact",
            ));
        }
        let id = chosen_id(id)?;
        self.execute_recorded(
            retry_key(&id),
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: current.member()?.as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: id.clone(),
                    body: Some(body),
                }),
                sender_contact_card: Vec::new(),
            }),
        )?;
        Ok(id)
    }

    /// Replaces the text of this user's group message `message_id`. The host
    /// checks the edit first, as for [`Client::edit_text`]. Calling again with
    /// the same `id`, a UUID, sends one edit.
    pub fn edit_group_text(
        &mut self,
        group_id: &str,
        message_id: &str,
        text: &str,
        id: Option<&str>,
    ) -> Result<(), ClientError> {
        let text = message_body(text, MAX_GROUP_APPLICATION_BYTES, true)?;
        let id = chosen_id(id)?;
        let group = self.active_group(group_id)?.group_id;
        let change = MessageChange::Edit {
            empty_text: text.is_empty(),
        };
        self.check_own_group_change(&group, message_id, change)?;
        self.execute_recorded(
            format!("send-group-change:{}", retry_key(&id)),
            proto::client_command::Body::SendGroupEdit(proto::SendGroupEdit {
                group_id: group,
                target_message_id: message_id.to_owned(),
                body: text.as_bytes().to_vec(),
                sender_timestamp_ms: now_ms(),
            }),
        )
    }

    /// Deletes this user's group message `message_id` for everyone.
    pub fn delete_group_message_for_everyone(
        &mut self,
        group_id: &str,
        message_id: &str,
    ) -> Result<(), ClientError> {
        let group = self.active_group(group_id)?.group_id;
        self.check_own_group_change(&group, message_id, MessageChange::Delete)?;
        self.send_group_change(proto::client_command::Body::SendGroupDeletion(
            proto::SendGroupDeletion {
                group_id: group,
                target_message_id: message_id.to_owned(),
                sender_timestamp_ms: now_ms(),
            },
        ))
    }

    /// Tells the group this user displayed `messages`, each named by its
    /// sender's hex member id (the `from` of its `GroupMessage` event) and
    /// its message id, in receipts of at most [`MAX_READ_RECEIPT_IDS`].
    /// Messages from a blocked member are left out, so blocking someone stops
    /// telling them when this user opened the group. So are those from someone
    /// no longer in the group, who could not read the receipt.
    pub fn mark_group_read(
        &mut self,
        group_id: &str,
        messages: &[(String, String)],
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let read = messages
            .iter()
            .filter(|(sender, _)| !self.is_blocked(sender))
            .filter_map(|(sender, message_id)| {
                let identity = state
                    .member_identities
                    .iter()
                    .find(|identity| member_hex(identity).as_deref() == Some(sender))?;
                Some(proto::GroupReadMessage {
                    original_sender_identity: identity.clone(),
                    message_id: message_id.clone(),
                })
            })
            .collect::<Vec<_>>();
        for batch in read.chunks(MAX_READ_RECEIPT_IDS) {
            self.send_group_change(proto::client_command::Body::SendGroupReadReceipts(
                proto::SendGroupReadReceipts {
                    group_id: state.group_id.clone(),
                    messages: batch.to_vec(),
                },
            ))?;
        }
        self.note_group_read(&state.group_id, messages)
    }

    /// Tells the group's open connections this user started or stopped
    /// typing. Never stored by the group relay.
    pub fn set_group_typing(&mut self, group_id: &str, typing: bool) -> Result<(), ClientError> {
        let group = self.active_group(group_id)?.group_id;
        self.send_group_change(proto::client_command::Body::SendGroupTyping(
            proto::SendGroupTyping {
                group_id: group,
                typing,
            },
        ))
    }

    fn send_group_change(&mut self, body: proto::client_command::Body) -> Result<(), ClientError> {
        self.execute_recorded(format!("send-group-change:{}", new_uuid()), body)
    }
}

/// The host event for a received 1:1 edit, deletion, read receipt, or
/// typing. `from` is the sender the core authenticated. None of them owes a
/// delivery receipt.
pub(super) fn direct_change(
    from: ContactRef,
    id: String,
    body: proto::direct_application::Body,
) -> Reading {
    use proto::direct_application::Body;
    Reading::of(match body {
        Body::Edit(edit) => EventBody::MessageEdited {
            from,
            edit_id: id,
            message_id: edit.message_id,
            text: card::sanitize_message(&edit.text),
        },
        Body::Deletion(deletion) => EventBody::MessageDeleted {
            from,
            deletion_id: id,
            message_id: deletion.message_id,
        },
        Body::ReadReceipt(receipt) => EventBody::Read {
            by: from,
            receipt_id: id,
            message_ids: receipt.message_ids,
        },
        Body::Typing(typing) => EventBody::Typing {
            from,
            typing: typing.typing,
        },
        _ => return Reading::NOTHING,
    })
}

/// The host event for a received group edit, deletion, read receipt, or
/// typing, or `None` for another kind, this device's own, or a sender key
/// that does not parse. `from` is the member MLS authenticated.
pub(super) fn group_change(body: &proto::app_event::Body, me: &MemberId) -> Option<EventBody> {
    use proto::app_event::Body;
    let other =
        |identity: &[u8]| member_hex(identity).filter(|id| *id != hex::encode(me.as_bytes()));
    Some(match body {
        Body::GroupMessageEdited(edited) => EventBody::GroupMessageEdited {
            group_id: hex::encode(&edited.group_id),
            from: other(&edited.sender_identity)?,
            edit_id: edited.message_id.clone(),
            message_id: edited.target_message_id.clone(),
            text: card::sanitize_message(&String::from_utf8_lossy(&edited.body)),
        },
        Body::GroupMessageDeleted(deleted) => EventBody::GroupMessageDeleted {
            group_id: hex::encode(&deleted.group_id),
            from: other(&deleted.sender_identity)?,
            deletion_id: deleted.message_id.clone(),
            message_id: deleted.target_message_id.clone(),
        },
        Body::GroupMessagesRead(read) => EventBody::GroupRead {
            group_id: hex::encode(&read.group_id),
            by: other(&read.reader_identity)?,
            message_ids: read.message_ids.clone(),
        },
        Body::GroupTypingChanged(typing) => EventBody::GroupTyping {
            group_id: hex::encode(&typing.group_id),
            from: other(&typing.sender_identity)?,
            typing: typing.typing,
        },
        _ => return None,
    })
}
