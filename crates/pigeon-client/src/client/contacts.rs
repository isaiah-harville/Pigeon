// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Message requests and blocking. The core enforces both: it caps waiting
//! requests and drops a blocked member's KeyPackages. The directory mirrors
//! them so a host can list requests and blocked members by name.

use super::{Client, ClientError, Contact, Relationship};
use crate::directory::{Blocked, ContactChange};

impl Client {
    /// Contacts whose message request waits for an answer, oldest first.
    pub fn requests(&self) -> impl Iterator<Item = &Contact> {
        self.directory
            .contacts
            .iter()
            .filter(|contact| contact.relationship == Relationship::IncomingRequest)
    }

    /// Members this user blocked.
    pub fn blocked(&self) -> &[Blocked] {
        &self.directory.blocked
    }

    /// Whether the member with this hex member id is blocked. A blocked
    /// member's group texts and reactions still arrive, with their id in
    /// `from`; a host collapses them behind "Message from a blocked person"
    /// and checks again when it shows them, so unblocking reveals them
    /// (ADR 0015).
    pub fn is_blocked(&self, member_id: &str) -> bool {
        self.directory
            .blocked
            .iter()
            .any(|blocked| blocked.member_id == member_id)
    }

    /// Accepts an incoming message request and tells the requester. Returns
    /// the acceptance's id, for a host that records it.
    pub fn accept_request(&mut self, contact: &Contact) -> Result<String, ClientError> {
        let contact = self.pending_request(contact)?;
        self.change_contact(ContactChange::Accept {
            member_id: contact.member_id,
            quiet: false,
        })
    }

    /// Accepts a request the user answered by adding the requester.
    pub(super) fn accept_quietly(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let contact = self.pending_request(contact)?;
        self.change_contact(ContactChange::Accept {
            member_id: contact.member_id,
            quiet: true,
        })
        .map(drop)
    }

    /// Declines an incoming message request without telling the requester.
    /// Their chat and anything they sent but the host has not acknowledged
    /// are dropped. A later request from them needs a fresh KeyPackage, so
    /// they reach this user again only by adding the card anew.
    pub fn decline_request(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let contact = self.pending_request(contact)?;
        self.change_contact(ContactChange::Decline {
            member_id: contact.member_id,
        })
        .map(drop)
    }

    /// Blocks a contact or a requester: the chat is dropped, anything of
    /// theirs the host has not acknowledged is dropped, and the core refuses
    /// every later KeyPackage of theirs, so they cannot open a chat again.
    /// Their frames on the relay are consumed, so they cannot fill the
    /// mailbox. Blocking twice is a no-op.
    pub fn block(&mut self, contact: &Contact) -> Result<(), ClientError> {
        self.change_contact(ContactChange::Block {
            member_id: contact.member_id.clone(),
            name: contact.name.clone(),
        })
        .map(drop)
    }

    /// Lifts a block. No chat opens until one side sends a fresh KeyPackage;
    /// adding their card does both at once.
    pub fn unblock(&mut self, blocked: &Blocked) -> Result<(), ClientError> {
        self.change_contact(ContactChange::Unblock {
            member_id: blocked.member_id.clone(),
        })
        .map(drop)
    }

    /// The directory's current entry for `contact`, if its request is still
    /// waiting.
    fn pending_request(&self, contact: &Contact) -> Result<Contact, ClientError> {
        match self.find_by_member(&contact.member()?) {
            Some(current) if current.relationship == Relationship::IncomingRequest => {
                Ok(current.clone())
            }
            _ => Err(ClientError::NotAllowed(
                "that contact has no pending request",
            )),
        }
    }
}
