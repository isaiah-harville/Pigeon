// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Contacts, message requests, and blocking. Contacts are named by member id.

use pigeon_client::client::{Attestation, Client, ClientError};
use pigeon_client::directory;

use super::{BlockedMember, Contact, MessagingClient, MessagingError};

#[uniffi::export]
impl MessagingClient {
    pub fn contacts(&self) -> Result<Vec<Contact>, MessagingError> {
        self.read(|client| Ok(client.contacts().iter().cloned().map(Into::into).collect()))
    }

    /// Contacts whose message request waits for an answer, oldest first.
    pub fn requests(&self) -> Result<Vec<Contact>, MessagingError> {
        self.read(|client| Ok(client.requests().cloned().map(Into::into).collect()))
    }

    pub fn blocked(&self) -> Result<Vec<BlockedMember>, MessagingError> {
        self.read(|client| Ok(client.blocked().iter().cloned().map(Into::into).collect()))
    }

    /// Adds a contact from a card link or QR payload. `mutual` means both
    /// people scanned each other in person: they are verified and message
    /// freely. Otherwise the first message is a request the other accepts.
    pub fn add_contact(&self, card: String, mutual: bool) -> Result<Contact, MessagingError> {
        Ok(self
            .change(|client| client.add_contact(&card, mutual))?
            .into())
    }

    /// Adds the contact the host's key directory `directory` holds for
    /// `account`. They message directly and the contact shows as vouched by
    /// that directory (ADR 0008). A different card for the same account
    /// later adds a second contact and a `DirectoryKeyChanged` event.
    pub fn add_vouched_contact(
        &self,
        card: Vec<u8>,
        directory: String,
        account: String,
    ) -> Result<Contact, MessagingError> {
        let attestation = Attestation::new(&card, &directory, &account)?;
        Ok(self
            .change(|client| client.add_vouched_contact(&attestation))?
            .into())
    }

    /// The safety number two people compare to verify each other.
    pub fn safety_number(&self, member_id: String) -> Result<String, MessagingError> {
        self.read(|client| {
            let contact = find_contact(client, &member_id)?;
            client.safety_number(&contact)
        })
    }

    /// Records that the user compared the safety number with this contact.
    pub fn mark_verified(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| client.mark_verified(&member_id))
    }

    pub fn rename_contact(&self, member_id: String, name: String) -> Result<(), MessagingError> {
        self.change(|client| client.rename(&member_id, &name))
    }

    /// Accepts a message request and returns the acceptance's id.
    pub fn accept_request(&self, member_id: String) -> Result<String, MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.accept_request(&contact)
        })
    }

    /// Declines a message request without telling the requester.
    pub fn decline_request(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.decline_request(&contact)
        })
    }

    pub fn block(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.block(&contact)
        })
    }

    pub fn unblock(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let blocked = client
                .blocked()
                .iter()
                .find(|blocked| blocked.member_id == member_id)
                .cloned()
                .ok_or_else(|| ClientError::UnknownContact(member_id.clone()))?;
            client.unblock(&blocked)
        })
    }
}

/// The contact with exactly this member id.
pub(super) fn find_contact(
    client: &Client,
    member_id: &str,
) -> Result<directory::Contact, ClientError> {
    client
        .contacts()
        .iter()
        .find(|contact| contact.member_id == member_id)
        .cloned()
        .ok_or_else(|| ClientError::UnknownContact(member_id.to_owned()))
}
