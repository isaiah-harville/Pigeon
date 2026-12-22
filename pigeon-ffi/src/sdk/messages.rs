// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Sending texts and attachments. Each call takes an optional `id`, a UUID
//! the host records before it calls. After a crash, calling again with the
//! same `id` sends nothing twice and returns the same message id.

use pigeon_client::attachment;

use super::{find_contact, Attachment, MessagingClient, MessagingError};

/// A fresh id for a message or an edit.
#[uniffi::export]
pub fn new_message_id() -> String {
    pigeon_client::client::new_uuid()
}

#[uniffi::export]
impl MessagingClient {
    /// Queues a text and returns its message id, which is `id` when given.
    /// Its `Sent` and `Delivered` events name that id.
    #[uniffi::method(default(id = None))]
    pub fn send_text(
        &self,
        member_id: String,
        text: String,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        self.send_message(member_id, text, Vec::new(), id)
    }

    /// `send_text` with attachments that `upload_attachment` stored. The text
    /// may be empty when there is one.
    #[uniffi::method(default(id = None))]
    pub fn send_message(
        &self,
        member_id: String,
        text: String,
        attachments: Vec<Attachment>,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        let attachments = pointers(&attachments)?;
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.send_message(&contact, &text, &attachments, id.as_deref())
        })
    }

    /// Queues a text to the group and returns its message id. The core makes
    /// that id, so record what this returns; `id` only names the call.
    #[uniffi::method(default(id = None))]
    pub fn send_group_text(
        &self,
        group_id: String,
        text: String,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        self.send_group_message(group_id, text, Vec::new(), id)
    }

    /// `send_group_text` with attachments that `upload_group_attachment`
    /// stored.
    #[uniffi::method(default(id = None))]
    pub fn send_group_message(
        &self,
        group_id: String,
        text: String,
        attachments: Vec<Attachment>,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        let attachments = pointers(&attachments)?;
        self.change(|client| {
            client.send_group_message(&group_id, &text, &attachments, id.as_deref())
        })
    }
}

fn pointers(attachments: &[Attachment]) -> Result<Vec<attachment::Attachment>, MessagingError> {
    attachments.iter().map(Attachment::pointer).collect()
}
