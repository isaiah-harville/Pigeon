// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the user decided about someone, told to their other devices and heard
//! from them. That the user verified someone in person is never told: it is
//! true on the device that scanned the code.

use pigeon_core::{AccountName, ClientCommand, MemberId, PersonId, wire_proto as proto};
use prost::Message;
use proto::ContactDecisionKind as Kind;

use super::contact_steps::stopped_here;
use super::events::Reading;
use super::person_events::{named, own_action};
use super::{Client, ClientError, Contact, Relationship, TrustLevel, derived_uuid, new_uuid};
use crate::card;
use crate::directory::{Account, Blocked, ContactChange, ContactStep, conversation_id};
use crate::event::OwnAction;

impl Client {
    /// What the user's other devices need to know about `step`, if anything.
    pub(super) fn decision_in(
        &self,
        step: &ContactStep,
    ) -> Result<Option<proto::ContactDecision>, ClientError> {
        if step.from_own_device || self.core.own_account()?.is_none() {
            return Ok(None);
        }
        Ok(match &step.change {
            ContactChange::Add { contact, card } => (contact.relationship == Relationship::Contact)
                .then(|| decision(Kind::Accepted, contact, card.clone())),
            ContactChange::Accept { member_id, .. } => match self.directory.contact(member_id) {
                Some(contact) => Some(decision(Kind::Accepted, contact, self.card_of(contact)?)),
                None => None,
            },
            ContactChange::Remove {
                member_id,
                declines: true,
                account,
            } => Some(about(Kind::Declined, member_id, account, "")),
            ContactChange::Remove { .. } | ContactChange::Request { .. } => None,
            ContactChange::Block {
                member_id,
                name,
                account,
            } => Some(about(Kind::Blocked, member_id, account, name)),
            ContactChange::Unblock { member_id, account } => {
                Some(about(Kind::Unblocked, member_id, account, ""))
            }
        })
    }

    /// Sends `decision` to the user's other devices, once per `id`.
    pub(super) fn tell_own_devices(
        &mut self,
        id: &str,
        decision: proto::ContactDecision,
    ) -> Result<(), ClientError> {
        self.execute(ClientCommand::tell_own_devices(
            format!("tell-own-devices:{id}"),
            derived_uuid(format!("tell:{id}").as_bytes()),
            decision,
            self.advertised_relays(),
        )?)
    }

    /// Tells the user's other devices that someone this user asked accepted.
    pub(super) fn tell_of_acceptance(&mut self, contact: &Contact) -> Result<(), ClientError> {
        if self.core.own_account()?.is_none() {
            return Ok(());
        }
        let accepted = decision(Kind::Accepted, contact, self.card_of(contact)?);
        self.tell_own_devices(&new_uuid(), accepted)
    }

    /// Tells the user's other devices that the user added a person here.
    pub(super) fn tell_of_person(&mut self, account: &AccountName) -> Result<(), ClientError> {
        if self.core.own_account()?.is_none() {
            return Ok(());
        }
        let accepted = about(Kind::Accepted, "", &Some(account.into()), "");
        self.tell_own_devices(&new_uuid(), accepted)
    }

    /// The contact's card as this device knows it, or nothing for one the core
    /// does not hold.
    pub(super) fn card_of(&self, contact: &Contact) -> Result<Vec<u8>, ClientError> {
        let member = contact.member()?;
        let states = self.snapshot()?.pairwise_contacts;
        Ok(states
            .into_iter()
            .find(|state| state.member_id == member.as_bytes())
            .map_or_else(Vec::new, |state| {
                encoded_card(contact, state.mailbox_address)
            }))
    }

    /// What a device of the user's needs to know about a contact they have.
    pub(super) fn accepted(
        &self,
        contact: &Contact,
    ) -> Result<proto::ContactDecision, ClientError> {
        Ok(decision(Kind::Accepted, contact, self.card_of(contact)?))
    }

    /// Does what the user decided on another of their devices. The event is
    /// read again until the host acknowledges it, and the user may decide
    /// otherwise here before that, so each one is done once.
    pub(super) fn read_decision(
        &mut self,
        event_id: &str,
        note: &proto::DeviceNoteReceived,
    ) -> Result<Reading, ClientError> {
        let Some(decision) = &note.decision else {
            return Ok(Reading::NOTHING);
        };
        let device = MemberId::from_bytes(&note.sender_member_id)?;
        let subject = match (&decision.account, decision.member_id.as_slice()) {
            (Some(_), _) => named(&decision.account)?.person_id(),
            (None, member) => PersonId::Device(MemberId::from_bytes(member)?),
        };
        if self.directory.last_decision.as_deref() != Some(event_id) {
            self.directory.last_decision = Some(event_id.to_owned());
            match self.follow_decision(decision) {
                Err(error) if stopped_here(&error) => {
                    self.directory.last_decision = None;
                    return Err(error);
                }
                _ => self.save()?,
            }
        }
        let name = || card::sanitize_name(&decision.name);
        let action = match decision.kind() {
            Kind::Accepted => OwnAction::Accepted { name: name() },
            Kind::Declined => OwnAction::Declined,
            Kind::Blocked => OwnAction::Blocked { name: name() },
            Kind::Unblocked => OwnAction::Unblocked,
            Kind::Unspecified => return Ok(Reading::NOTHING),
        };
        Ok(own_action(&device, conversation_id(&subject), action))
    }

    fn follow_decision(&mut self, decision: &proto::ContactDecision) -> Result<(), ClientError> {
        let member_id = hex::encode(&decision.member_id);
        let account = decision
            .account
            .as_ref()
            .map(|_| named(&decision.account))
            .transpose()?;
        let stored = account.as_ref().map(Account::from);
        let known = self.directory.contact(&member_id).cloned();
        let change = match decision.kind() {
            Kind::Accepted => return self.follow_acceptance(decision, known),
            Kind::Declined => match known {
                Some(contact) if contact.relationship == Relationship::IncomingRequest => {
                    ContactChange::Remove {
                        member_id,
                        account: stored,
                        declines: true,
                    }
                }
                _ => return Ok(()),
            },
            Kind::Blocked => ContactChange::Block {
                name: known.map_or_else(
                    || card::sanitize_name(&decision.name),
                    |contact| contact.name,
                ),
                member_id,
                account: stored,
            },
            Kind::Unblocked => ContactChange::Unblock {
                member_id,
                account: stored,
            },
            Kind::Unspecified => return Ok(()),
        };
        self.change_contact_from(change, true).map(drop)
    }

    /// Someone the user accepted elsewhere is a contact here too. A block made
    /// here stands.
    fn follow_acceptance(
        &mut self,
        decision: &proto::ContactDecision,
        known: Option<Contact>,
    ) -> Result<(), ClientError> {
        let member_id = hex::encode(&decision.member_id);
        let account = match &decision.account {
            Some(_) => Some(named(&decision.account)?),
            None => None,
        };
        let is_blocked = self.is_blocked(&member_id)
            || account
                .as_ref()
                .is_some_and(|account| self.is_person_blocked(account));
        if is_blocked {
            return Ok(());
        }
        let change = match known {
            Some(contact) if contact.relationship != Relationship::IncomingRequest => None,
            Some(_) => Some(ContactChange::Accept {
                member_id,
                quiet: true,
            }),
            None if decision.contact_card.is_empty() => None,
            None => {
                let card = card::verify(&decision.contact_card)?;
                let is_theirs = card.member_id.as_bytes().as_slice() == decision.member_id;
                (is_theirs && card.member_id != self.member_id()).then(|| ContactChange::Add {
                    contact: Contact {
                        member_id,
                        name: card::sanitize_name(&decision.name),
                        relays: card.relay_urls,
                        relationship: Relationship::Contact,
                        trust: TrustLevel::Unverified,
                        preferred_relay: None,
                        account: None,
                    },
                    card: card.encoded,
                })
            }
        };
        if let Some(change) = change {
            self.change_contact_from(change, true)?;
        }
        match account {
            Some(account) if self.core.person(&account.person_id())?.is_some() => {
                self.accept_person(&account.person_id())
            }
            Some(account) if account.is_linked() => Ok(()),
            Some(account) => {
                self.want_list(&account);
                let awaited = Account::from(&account);
                if !self.directory.awaited_persons.contains(&awaited) {
                    self.directory.awaited_persons.push(awaited);
                }
                self.save()
            }
            None => Ok(()),
        }
    }
}

pub(super) fn blocked(blocked: &Blocked) -> proto::ContactDecision {
    about(
        Kind::Blocked,
        &blocked.member_id,
        &blocked.account,
        &blocked.name,
    )
}

fn about(
    kind: Kind,
    member_id: &str,
    account: &Option<Account>,
    name: &str,
) -> proto::ContactDecision {
    proto::ContactDecision {
        kind: kind as i32,
        account: account.as_ref().map(|account| proto::AccountName {
            directory: account.directory.clone(),
            account: account.account.clone(),
        }),
        member_id: hex::decode(member_id).unwrap_or_default(),
        name: name.to_owned(),
        contact_card: Vec::new(),
        linked_devices: Vec::new(),
    }
}

fn decision(kind: Kind, contact: &Contact, contact_card: Vec<u8>) -> proto::ContactDecision {
    proto::ContactDecision {
        contact_card,
        ..about(kind, &contact.member_id, &contact.account, &contact.name)
    }
}

/// A card that says what this device knows of the contact.
pub(super) fn encoded_card(contact: &Contact, mailbox_address: Vec<u8>) -> Vec<u8> {
    proto::ContactCard {
        version: pigeon_core::CONTACT_CARD_VERSION,
        name: contact.name.clone(),
        relay_urls: contact.relays.clone(),
        member_id: hex::decode(&contact.member_id).unwrap_or_default(),
        mailbox_address,
    }
    .encode_to_vec()
}
