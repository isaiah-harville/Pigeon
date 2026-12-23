// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Edits, deletes for everyone, read receipts, and typing (ADR 0014). The
//! host checks an edit or delete with `check_message_change` before offering
//! it, passing member ids as bytes.

use super::{MessagingClient, MessagingError, find_contact};

/// One group message a read receipt names: its sender's member id, hex, and
/// its message id.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct GroupReadMessage {
    pub sender: String,
    pub message_id: String,
}

#[uniffi::export]
impl MessagingClient {
    /// Replaces the text of this user's message `message_id` to the contact
    /// and returns the edit's id, which is `id` when given. The text may be
    /// empty only when the message has attachments.
    #[uniffi::method(default(id = None))]
    pub fn edit_text(
        &self,
        member_id: String,
        message_id: String,
        text: String,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.edit_text(&contact, &message_id, &text, id.as_deref())
        })
    }

    pub fn delete_for_everyone(
        &self,
        member_id: String,
        message_id: String,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.delete_for_everyone(&contact, &message_id)
        })
    }

    pub fn mark_read(
        &self,
        member_id: String,
        message_ids: Vec<String>,
    ) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.mark_read(&contact, &message_ids)
        })
    }

    pub fn set_typing(&self, member_id: String, typing: bool) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.set_typing(&contact, typing)
        })
    }

    #[uniffi::method(default(id = None))]
    pub fn edit_group_text(
        &self,
        group_id: String,
        message_id: String,
        text: String,
        id: Option<String>,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.edit_group_text(&group_id, &message_id, &text, id.as_deref()))
    }

    pub fn delete_group_message_for_everyone(
        &self,
        group_id: String,
        message_id: String,
    ) -> Result<(), MessagingError> {
        self.change(|client| client.delete_group_message_for_everyone(&group_id, &message_id))
    }

    pub fn mark_group_read(
        &self,
        group_id: String,
        messages: Vec<GroupReadMessage>,
    ) -> Result<(), MessagingError> {
        let messages: Vec<_> = messages
            .into_iter()
            .map(|message| (message.sender, message.message_id))
            .collect();
        self.change(|client| client.mark_group_read(&group_id, &messages))
    }

    pub fn set_group_typing(&self, group_id: String, typing: bool) -> Result<(), MessagingError> {
        self.change(|client| client.set_group_typing(&group_id, typing))
    }
}
