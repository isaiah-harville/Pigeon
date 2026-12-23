// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Changes to a contact that touch both the core and the directory. Each is
//! written into the directory before the core makes it and cleared once both
//! hold it, so a crash or a failed write between the two is finished by the
//! next change or the next open, never left half done. Every core command
//! derives its id from the step, so finishing a step again repeats nothing.

use std::collections::BTreeSet;

use pigeon_core::{wire_proto as proto, ClientCommand, Error as CoreError, MemberId, PersonId};

use super::quiet::quiet_id;
use super::{new_uuid, Client, ClientError, Contact, Relationship};
use crate::card;
use crate::directory::{Account, Blocked, ContactChange, ContactStep};

impl Client {
    /// Makes `change` in the core and the directory. Returns the step's id,
    /// which an acceptance sends as its own.
    pub(super) fn change_contact(&mut self, change: ContactChange) -> Result<String, ClientError> {
        self.change_contact_from(change, false)
    }

    /// `from_own_device` when another of this user's devices made the change
    /// first. Then nobody else is told: that device did.
    pub(super) fn change_contact_from(
        &mut self,
        change: ContactChange,
        from_own_device: bool,
    ) -> Result<String, ClientError> {
        self.finish_contact_step()?;
        let id = new_uuid();
        self.directory.contact_step = Some(ContactStep {
            id: id.clone(),
            change,
            from_own_device,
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
        if self.mirror_relationships()? {
            self.save()?;
        }
        Ok(())
    }

    /// Gives every contact the relationship the core holds. Returns whether
    /// any differed.
    pub(super) fn mirror_relationships(&mut self) -> Result<bool, ClientError> {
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
        Ok(changed)
    }

    pub(super) fn apply_contact_step(&mut self, step: &ContactStep) -> Result<(), ClientError> {
        let decision = self.decision_in(step)?;
        self.make_change(step)?;
        self.mirror_relationships()?;
        match decision {
            Some(decision) => self.tell_own_devices(&step.id, decision),
            None => Ok(()),
        }
    }

    fn make_change(&mut self, step: &ContactStep) -> Result<(), ClientError> {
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
                if !step.from_own_device {
                    self.send_acceptance(acceptance, &member)?;
                }
                if let Some(stored) = self.directory.find_mut(member_id) {
                    stored.relationship = Relationship::Contact;
                }
                Ok(())
            }
            ContactChange::Remove {
                account: Some(account),
                ..
            } => {
                let dropped = self.drop_person(account, |person| {
                    ClientCommand::remove_person(
                        format!("remove-contact:{}", step.id),
                        person,
                        false,
                    )
                })?;
                self.forget_person(account, dropped)
            }
            ContactChange::Remove { member_id, .. } => {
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
            ContactChange::Block {
                member_id,
                name,
                account: Some(account),
            } => {
                let mut dropped = self.drop_person(account, |person| {
                    ClientCommand::remove_person(
                        format!("block-pairwise-contact:{}", step.id),
                        person,
                        true,
                    )
                })?;
                dropped.extend(self.devices_of(account));
                if !self.is_person_blocked(&account.name()?) {
                    let devices = dropped.iter().cloned().collect();
                    self.directory.blocked.push(Blocked {
                        member_id: member_id.clone(),
                        name: name.clone(),
                        account: Some(account.clone()),
                        devices,
                    });
                }
                self.forget_person(account, dropped)
            }
            ContactChange::Block {
                member_id,
                name,
                account: None,
            } => {
                let member = member_of(member_id)?;
                self.execute(ClientCommand::block_pairwise_contact(
                    format!("block-pairwise-contact:{}", step.id),
                    member,
                )?)?;
                if !self.is_blocked(member_id) {
                    self.directory.blocked.push(Blocked {
                        member_id: member_id.clone(),
                        name: name.clone(),
                        account: None,
                        devices: Vec::new(),
                    });
                }
                self.forget(&member)
            }
            ContactChange::Unblock {
                account: Some(account),
                ..
            } => {
                self.execute(ClientCommand::unblock_person(
                    format!("unblock-pairwise-contact:{}", step.id),
                    account.person_id()?,
                )?)?;
                self.directory
                    .blocked
                    .retain(|entry| entry.account.as_ref() != Some(account));
                Ok(())
            }
            ContactChange::Unblock {
                member_id,
                account: None,
            } => {
                self.execute(ClientCommand::unblock_pairwise_contact(
                    format!("unblock-pairwise-contact:{}", step.id),
                    member_of(member_id)?,
                )?)?;
                self.directory
                    .blocked
                    .retain(|entry| entry.account.is_some() || entry.member_id != *member_id);
                Ok(())
            }
        }
    }

    /// Tells everyone's devices on the other side that their request was
    /// accepted.
    fn send_acceptance(&mut self, id: String, member: &MemberId) -> Result<(), ClientError> {
        use proto::direct_application::Body;
        let acceptance = proto::DirectApplication {
            application_id: id.clone(),
            body: Some(Body::ContactAcceptance(proto::DirectContactAcceptance {})),
        };
        let to = self.person_behind(member)?;
        let command = self.direct_command(&to, acceptance, Vec::new())?;
        self.execute_proto(id, command)
    }

    /// The contacts, by member id, that are devices of `account`.
    fn devices_of<'a>(&'a self, account: &'a Account) -> impl Iterator<Item = String> + 'a {
        self.directory
            .contacts
            .iter()
            .filter(|contact| contact.account.as_ref() == Some(account))
            .map(|contact| contact.member_id.clone())
    }

    /// Runs the command that drops the person and returns the member ids of the
    /// chats it dropped. Some may be with devices the directory has not met.
    fn drop_person(
        &mut self,
        account: &Account,
        command: impl FnOnce(PersonId) -> Result<ClientCommand, CoreError>,
    ) -> Result<BTreeSet<String>, ClientError> {
        let before = self.core_members()?;
        self.execute(command(account.person_id()?)?)?;
        let after = self.core_members()?;
        Ok(before.difference(&after).cloned().collect())
    }

    fn core_members(&self) -> Result<BTreeSet<String>, ClientError> {
        let states = self.snapshot()?.pairwise_contacts;
        Ok(states
            .iter()
            .map(|state| hex::encode(&state.member_id))
            .collect())
    }

    fn forget_person(
        &mut self,
        account: &Account,
        mut devices: BTreeSet<String>,
    ) -> Result<(), ClientError> {
        devices.extend(self.devices_of(account));
        for member_id in devices {
            self.forget(&member_of(&member_id)?)?;
        }
        self.settle_events_about(&account.person_id()?)
    }

    /// Registers the card and lists the contact with the relationship the
    /// core holds: a request that arrived first is still a request.
    fn finish_add(&mut self, id: &str, contact: &Contact, card: &[u8]) -> Result<(), ClientError> {
        let card = card::verify(card)?;
        self.register_in_core(id, &card, contact.relationship)?;
        // The core unblocks a member whose card is added; so does the list.
        self.directory
            .blocked
            .retain(|blocked| blocked.account.is_some() || blocked.member_id != contact.member_id);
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
        self.settle_events_about(&PersonId::Device(*member))?;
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
