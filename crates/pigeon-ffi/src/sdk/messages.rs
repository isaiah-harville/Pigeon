// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Sending messages. Each call takes an optional `id`, a UUID
//! the host records before it calls. After a crash, calling again with the
//! same `id` sends nothing twice and returns the same message id.

use pigeon_client::client::Draft;

use super::{Attachment, LinkPreview, MessagingClient, MessagingError, find_contact};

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
        self.send_message(member_id, text, Vec::new(), None, None, id)
    }

    /// `send_text` with attachments that `upload_attachment` stored, a preview
    /// of a link the text shows, or the text it answers, which is cut to one
    /// line of 80 characters. The text may be empty when there is an
    /// attachment.
    #[uniffi::method(default(attachments = [], link_preview = None, reply_quote = None, id = None))]
    pub fn send_message(
        &self,
        member_id: String,
        text: String,
        attachments: Vec<Attachment>,
        link_preview: Option<LinkPreview>,
        reply_quote: Option<String>,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        let draft = draft(text, &attachments, link_preview)?;
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.send_message(&contact, &draft, reply_quote.as_deref(), id.as_deref())
        })
    }

    /// Sends a message again, with what you recorded for it, when the relay may
    /// have lost it. The contact keeps one copy and answers with another
    /// `Delivered`. Does nothing while the first copy still waits for a relay or
    /// for the chat to open.
    #[uniffi::method(default(attachments = [], link_preview = None, reply_quote = None))]
    #[allow(clippy::too_many_arguments)]
    pub fn resend(
        &self,
        member_id: String,
        message_id: String,
        sent_at_ms: i64,
        text: String,
        attachments: Vec<Attachment>,
        link_preview: Option<LinkPreview>,
        reply_quote: Option<String>,
    ) -> Result<(), MessagingError> {
        let draft = draft(text, &attachments, link_preview)?;
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.resend(
                &contact,
                &message_id,
                &draft,
                reply_quote.as_deref(),
                sent_at_ms,
            )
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
        self.send_group_message(group_id, text, Vec::new(), None, None, id)
    }

    /// `send_group_text` with attachments that `upload_group_attachment`
    /// stored, a preview of a link the text shows, or the id of the group
    /// message it answers.
    #[uniffi::method(default(attachments = [], link_preview = None, reply_to = None, id = None))]
    pub fn send_group_message(
        &self,
        group_id: String,
        text: String,
        attachments: Vec<Attachment>,
        link_preview: Option<LinkPreview>,
        reply_to: Option<String>,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        let draft = draft(text, &attachments, link_preview)?;
        self.change(|client| {
            client.send_group_message(&group_id, &draft, reply_to.as_deref(), id.as_deref())
        })
    }
}

fn draft(
    text: String,
    attachments: &[Attachment],
    link_preview: Option<LinkPreview>,
) -> Result<Draft, MessagingError> {
    Ok(Draft {
        text,
        attachments: attachments
            .iter()
            .map(Attachment::pointer)
            .collect::<Result<_, _>>()?,
        link_preview: link_preview.map(Into::into),
    })
}
