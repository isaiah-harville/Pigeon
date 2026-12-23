// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Reactions, screenshot notices, ephemeral chats, and shared relays, as the
//! Pigeon app sends them.

use super::{MessagingClient, MessagingError, find_contact};

#[uniffi::export]
impl MessagingClient {
    /// Sets this user's reaction to a message in the chat, whoever sent it, or
    /// removes it when `reaction` is absent. Returns the reaction's own id.
    pub fn send_reaction(
        &self,
        member_id: String,
        message_id: String,
        reaction: Option<String>,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.send_reaction(&contact, &message_id, reaction.as_deref())
        })
    }

    /// `send_reaction` for a group message. Record your own reaction
    /// yourself: no event reports it.
    pub fn send_group_reaction(
        &self,
        group_id: String,
        message_id: String,
        reaction: Option<String>,
    ) -> Result<(), MessagingError> {
        self.change(|client| {
            client.send_group_reaction(&group_id, &message_id, reaction.as_deref())
        })
    }

    /// Tells the contact this user took a screenshot of the chat. Returns the
    /// notice's id, which is `id` when given.
    #[uniffi::method(default(id = None))]
    pub fn send_screenshot_notice(
        &self,
        member_id: String,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.send_screenshot_notice(&contact, id.as_deref())
        })
    }

    /// Turns the ephemeral chat on or off for both sides. Only the apps give
    /// it meaning: while it is on, keep the chat's messages out of storage.
    /// Returns the change's own id.
    pub fn set_ephemeral(
        &self,
        member_id: String,
        enabled: bool,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.set_ephemeral(&contact, enabled)
        })
    }

    /// Suggests 1 to 8 `wss://` relays to the contact, who decides whether to
    /// use them. Returns the suggestion's id, which is `id` when given.
    #[uniffi::method(default(id = None))]
    pub fn recommend_relays(
        &self,
        member_id: String,
        relay_urls: Vec<String>,
        id: Option<String>,
    ) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.recommend_relays(&contact, &relay_urls, id.as_deref())
        })
    }
}
