// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Contacts, message requests, and blocking. Contacts are named by member id.

use pigeon_client::client::{Attestation, Client, ClientError};
use pigeon_client::directory;

use super::{BlockedMember, Contact, MessagingClient, MessagingError};

#[uniffi::export]
impl MessagingClient {
    pub fn contacts(&self) -> Result<Vec<Contact>, MessagingError> {
        self.read(|client| records(client, client.contacts()))
    }

    /// Contacts whose message request waits for an answer, oldest first.
    pub fn requests(&self) -> Result<Vec<Contact>, MessagingError> {
        self.read(|client| records(client, client.requests()))
    }

    pub fn blocked(&self) -> Result<Vec<BlockedMember>, MessagingError> {
        self.read(|client| Ok(client.blocked().iter().cloned().map(Into::into).collect()))
    }

    /// Adds a contact from a card link or QR payload. `mutual` means both
    /// people scanned each other in person: they are verified and message
    /// freely. Otherwise the first message is a request the other accepts.
    pub fn add_contact(&self, card: String, mutual: bool) -> Result<Contact, MessagingError> {
        self.change(|client| {
            let added = client.add_contact(&card, mutual)?;
            record(client, added)
        })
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
        self.change(|client| {
            let added = client.add_vouched_contact(&attestation)?;
            record(client, added)
        })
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

    /// Forgets a contact and the chat with them, without telling them. A
    /// request they send later still arrives; `block` stops that too.
    pub fn remove_contact(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.remove_contact(&contact)
        })
    }

    /// Turns a contact into a message request of this user's, for someone who
    /// was scanned in person and has not scanned this user back.
    pub fn make_request(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.make_request(&contact)
        })
    }

    /// Sends to `relay`, one of the contact's, before their others, which
    /// still get what it does not take soon. Without one, all get it at once.
    pub fn set_preferred_relay(
        &self,
        member_id: String,
        relay: Option<String>,
    ) -> Result<(), MessagingError> {
        self.change(|client| {
            let contact = find_contact(client, &member_id)?;
            client.set_preferred_relay(&contact, relay.as_deref())
        })
    }

    /// Blocks a contact, a requester, or anyone else by member id, such as a
    /// member of a shared group. The blocked list shows `name`, or the
    /// contact's name when it is absent.
    #[uniffi::method(default(name = None))]
    pub fn block(&self, member_id: String, name: Option<String>) -> Result<(), MessagingError> {
        self.change(|client| {
            let name = name
                .or_else(|| Some(find_contact(client, &member_id).ok()?.name))
                .unwrap_or_default();
            client.block_member(&member_id, &name)
        })
    }

    /// Whether this device, or this person, is blocked.
    pub fn is_blocked(&self, member_id: String) -> Result<bool, MessagingError> {
        self.read(|client| {
            let mut blocked = client.blocked().iter();
            Ok(client.is_blocked(&member_id) || blocked.any(|entry| names(entry, &member_id)))
        })
    }

    /// Lifts a block. `member_id` is the one in `blocked`, or a person id.
    pub fn unblock(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| {
            let blocked = client
                .blocked()
                .iter()
                .find(|blocked| names(blocked, &member_id))
                .cloned()
                .ok_or_else(|| ClientError::UnknownContact(member_id.clone()))?;
            client.unblock(&blocked)
        })
    }
}

fn records<'a>(
    client: &Client,
    contacts: impl IntoIterator<Item = &'a directory::Contact>,
) -> Result<Vec<Contact>, ClientError> {
    let chats = client.chats()?;
    Ok(contacts
        .into_iter()
        .map(|contact| {
            let chat = chats.get(&contact.member_id).copied().unwrap_or_default();
            Contact::of(contact.clone(), chat)
        })
        .collect())
}

fn record(client: &Client, contact: directory::Contact) -> Result<Contact, ClientError> {
    Ok(records(client, [&contact])?.remove(0))
}

/// Whether `id` is the entry's member id or its person's id.
fn names(blocked: &directory::Blocked, id: &str) -> bool {
    let person = blocked.account.as_ref().map(directory::Account::person_id);
    let person = person.and_then(Result::ok);
    blocked.member_id == id
        || person.is_some_and(|person| directory::conversation_id(&person) == id)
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
