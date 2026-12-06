// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Message requests and blocking. The core enforces both: it caps waiting
//! requests and drops a blocked member's KeyPackages. The directory mirrors
//! them so a host can list requests and blocked members by name.

use pigeon_core::{wire_proto as proto, ClientCommand, MemberId};
use sha2::{Digest, Sha256};

use super::{new_uuid, Client, ClientError, Contact, Relationship};
use crate::directory::Blocked;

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
        let member = contact.member()?;
        self.execute(ClientCommand::set_pairwise_relationship(
            format!(
                "set-pairwise-relationship:{}:contact",
                hex::encode(Sha256::digest(member.as_bytes()))
            ),
            member,
            proto::PairwiseRelationship::Contact,
        )?)?;
        if let Some(stored) = self.directory.find_mut(&contact.member_id) {
            stored.relationship = Relationship::Contact;
        }
        self.save()?;
        let id = new_uuid();
        self.execute(ClientCommand::send_direct_contact_acceptance(&id, member)?)?;
        Ok(id)
    }

    /// Declines an incoming message request without telling the requester.
    /// Their chat and anything they sent but the host has not acknowledged
    /// are dropped. A later request from them needs a fresh KeyPackage, so
    /// they reach this user again only by adding the card anew.
    pub fn decline_request(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let contact = self.pending_request(contact)?;
        let member = contact.member()?;
        self.execute(ClientCommand::remove_pairwise_contact(
            member_command_id("decline-request", &member),
            member,
        )?)?;
        self.forget(&member)
    }

    /// Blocks a contact or a requester: the chat is dropped, anything of
    /// theirs the host has not acknowledged is dropped, and the core refuses
    /// every later KeyPackage of theirs, so they cannot open a chat again.
    /// Their frames on the relay are consumed, so they cannot fill the
    /// mailbox. Blocking twice is a no-op.
    pub fn block(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let member = contact.member()?;
        self.execute(ClientCommand::block_pairwise_contact(
            member_command_id("block-pairwise-contact", &member),
            member,
        )?)?;
        if !self
            .directory
            .blocked
            .iter()
            .any(|blocked| blocked.member_id == contact.member_id)
        {
            self.directory.blocked.push(Blocked {
                member_id: contact.member_id.clone(),
                name: contact.name.clone(),
            });
        }
        self.forget(&member)
    }

    /// Lifts a block. No chat opens until one side sends a fresh KeyPackage;
    /// adding their card does both at once.
    pub fn unblock(&mut self, blocked: &Blocked) -> Result<(), ClientError> {
        let member = MemberId::from_bytes(&hex::decode(&blocked.member_id).unwrap_or_default())?;
        self.execute(ClientCommand::unblock_pairwise_contact(
            member_command_id("unblock-pairwise-contact", &member),
            member,
        )?)?;
        self.directory
            .blocked
            .retain(|entry| entry.member_id != blocked.member_id);
        self.save()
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

    /// Drops a member the core no longer holds from the directory, and
    /// settles their unacknowledged events so none reaches the host later.
    fn forget(&mut self, member: &MemberId) -> Result<(), ClientError> {
        self.settle_events_from(member)?;
        let key = hex::encode(member.as_bytes());
        self.directory
            .contacts
            .retain(|contact| contact.member_id != key);
        self.save()
    }
}

/// A fresh id each time, so blocking again after an unblock is a new command
/// rather than a replay the core absorbs.
fn member_command_id(prefix: &str, member: &MemberId) -> String {
    format!(
        "{prefix}:{}:{}",
        hex::encode(Sha256::digest(member.as_bytes())),
        new_uuid()
    )
}
