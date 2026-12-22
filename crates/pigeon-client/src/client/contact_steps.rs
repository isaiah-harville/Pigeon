// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Changes to a contact that touch both the core and the directory. Each is
//! written into the directory before the core makes it and cleared once both
//! hold it, so a crash or a failed write between the two is finished by the
//! next change or the next open, never left half done. Every core command
//! derives its id from the step, so finishing a step again repeats nothing.

use pigeon_core::{wire_proto as proto, ClientCommand, Error as CoreError, MemberId};

use super::quiet::quiet_id;
use super::{new_uuid, Client, ClientError, Contact, Relationship};
use crate::card;
use crate::directory::{Blocked, ContactChange, ContactStep};

impl Client {
    /// Makes `change` in the core and the directory. Returns the step's id,
    /// which an acceptance sends as its own.
    pub(super) fn change_contact(&mut self, change: ContactChange) -> Result<String, ClientError> {
        self.finish_contact_step()?;
        let id = new_uuid();
        self.directory.contact_step = Some(ContactStep {
            id: id.clone(),
            change,
        });
        if let Err(error) = self.save() {
            self.directory.contact_step = None;
            return Err(error);
        }
        self.finish_contact_step()?;
        Ok(id)
    }

    /// Finishes the change a crash or a failed write interrupted, if any. A
    /// change the core refuses is dropped. One that storage or a locked key
    /// store stopped stays, since part of it may be done.
    pub(super) fn finish_contact_step(&mut self) -> Result<(), ClientError> {
        let Some(step) = self.directory.contact_step.clone() else {
            return Ok(());
        };
        let applied = self.apply_contact_step(&step);
        if matches!(&applied, Err(error) if stopped_here(error)) {
            return applied;
        }
        self.directory.contact_step = None;
        self.save()?;
        applied
    }

    /// Brings the directory in line with the core as the client opens: the
    /// interrupted change is finished, and a relationship the two disagree on
    /// becomes the core's, which decides what may be sent.
    pub(super) fn reconcile_contacts(&mut self) -> Result<(), ClientError> {
        match self.finish_contact_step() {
            Err(error) if stopped_here(&error) && !error.needs_keys() => return Err(error),
            _ => {}
        }
        let mut changed = false;
        for state in self.snapshot()?.pairwise_contacts {
            let Some(relationship) = relationship(&state) else {
                continue;
            };
            let member_id = hex::encode(&state.member_id);
            if let Some(contact) = self.directory.find_mut(&member_id) {
                changed |= contact.relationship != relationship;
                contact.relationship = relationship;
            }
        }
        if changed {
            self.save()?;
        }
        Ok(())
    }

    pub(super) fn apply_contact_step(&mut self, step: &ContactStep) -> Result<(), ClientError> {
        match &step.change {
            ContactChange::Add { contact, card } => self.finish_add(&step.id, contact, card),
            ContactChange::Accept { member_id, quiet } => {
                let member = member_of(member_id)?;
                let acceptance = if *quiet {
                    self.note_quiet_seed(&step.id);
                    quiet_id(&step.id, &member)
                } else {
                    step.id.clone()
                };
                self.execute(ClientCommand::set_pairwise_relationship(
                    format!("accept-request:{}", step.id),
                    member,
                    proto::PairwiseRelationship::Contact,
                )?)?;
                self.execute(ClientCommand::send_direct_contact_acceptance(
                    &acceptance,
                    member,
                )?)?;
                if let Some(stored) = self.directory.find_mut(member_id) {
                    stored.relationship = Relationship::Contact;
                }
                Ok(())
            }
            ContactChange::Remove { member_id } => {
                let member = member_of(member_id)?;
                if self.core_relationship(&member)?.is_some() {
                    self.execute(ClientCommand::remove_pairwise_contact(
                        format!("remove-contact:{}", step.id),
                        member,
                    )?)?;
                }
                self.forget(&member)
            }
            ContactChange::Request { member_id } => {
                self.execute(ClientCommand::set_pairwise_relationship(
                    format!("make-request:{}", step.id),
                    member_of(member_id)?,
                    proto::PairwiseRelationship::OutgoingRequest,
                )?)?;
                if let Some(stored) = self.directory.find_mut(member_id) {
                    stored.relationship = Relationship::OutgoingRequest;
                }
                Ok(())
            }
            ContactChange::Block { member_id, name } => {
                let member = member_of(member_id)?;
                self.execute(ClientCommand::block_pairwise_contact(
                    format!("block-pairwise-contact:{}", step.id),
                    member,
                )?)?;
                if !self.is_blocked(member_id) {
                    self.directory.blocked.push(Blocked {
                        member_id: member_id.clone(),
                        name: name.clone(),
                    });
                }
                self.forget(&member)
            }
            ContactChange::Unblock { member_id } => {
                self.execute(ClientCommand::unblock_pairwise_contact(
                    format!("unblock-pairwise-contact:{}", step.id),
                    member_of(member_id)?,
                )?)?;
                self.directory
                    .blocked
                    .retain(|entry| entry.member_id != *member_id);
                Ok(())
            }
        }
    }

    /// Registers the card and lists the contact with the relationship the
    /// core holds: a request that arrived first is still a request.
    fn finish_add(&mut self, id: &str, contact: &Contact, card: &[u8]) -> Result<(), ClientError> {
        let card = card::verify(card)?;
        self.register_in_core(id, &card, contact.relationship)?;
        // The core unblocks a member whose card is added; so does the list.
        self.directory
            .blocked
            .retain(|blocked| blocked.member_id != contact.member_id);
        let added = Contact {
            relationship: self
                .core_relationship(&card.member_id)?
                .unwrap_or(contact.relationship),
            ..contact.clone()
        };
        match self.directory.find_mut(&contact.member_id) {
            Some(stored) => *stored = added,
            None => self.directory.contacts.push(added),
        }
        Ok(())
    }

    /// Settles a member's unacknowledged events so none reaches the host
    /// later, and drops them from the directory.
    fn forget(&mut self, member: &MemberId) -> Result<(), ClientError> {
        self.settle_events_from(member)?;
        let key = hex::encode(member.as_bytes());
        self.directory
            .contacts
            .retain(|contact| contact.member_id != key);
        Ok(())
    }

    /// The core's relationship with `member`, or `None` when it holds no
    /// such contact.
    pub(super) fn core_relationship(
        &self,
        member: &MemberId,
    ) -> Result<Option<Relationship>, ClientError> {
        Ok(self
            .snapshot()?
            .pairwise_contacts
            .iter()
            .find(|state| state.member_id == member.as_bytes())
            .and_then(relationship))
    }
}

fn relationship(state: &proto::PairwiseContactState) -> Option<Relationship> {
    match state.relationship() {
        proto::PairwiseRelationship::Contact => Some(Relationship::Contact),
        proto::PairwiseRelationship::OutgoingRequest => Some(Relationship::OutgoingRequest),
        proto::PairwiseRelationship::IncomingRequest => Some(Relationship::IncomingRequest),
        proto::PairwiseRelationship::Unspecified => None,
    }
}

fn member_of(member_id: &str) -> Result<MemberId, ClientError> {
    MemberId::from_bytes(&hex::decode(member_id).unwrap_or_default())
        .map_err(|_| ClientError::UnknownContact(member_id.to_owned()))
}

/// Whether storage or an unreadable key stopped the change, so trying it again
/// can finish it.
pub(super) fn stopped_here(error: &ClientError) -> bool {
    error.needs_keys()
        || matches!(
            error,
            ClientError::Vault(_) | ClientError::Core(CoreError::Persistence(_))
        )
}
