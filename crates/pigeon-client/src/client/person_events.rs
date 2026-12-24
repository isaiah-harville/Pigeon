// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Core events about people who use several devices: a contact that proved to
//! be one of them, devices that came and went, and what this user did on
//! another device of theirs.

use pigeon_core::{AccountName, MemberId, PersonId, wire_proto as proto};

use super::changes::shown_edit;
use super::content::{quote, shareable_relays, shown_reaction};
use super::events::{Reading, attachments};
use super::relays::CardUpdate;
use super::{Client, ClientError, Contact, Relationship, TrustLevel, now_ms};
use crate::card;
use crate::directory::{Account, conversation_id};
use crate::event::{ContactRef, DeviceChange, LinkPreview, OwnAction, PersonEvent};

impl Client {
    /// Reads an event about a person, or returns `None` for another kind.
    pub(super) fn read_person_event(
        &mut self,
        event_id: &str,
        body: &proto::app_event::Body,
    ) -> Result<Option<Reading>, ClientError> {
        use proto::app_event::Body;
        Ok(Some(match body {
            Body::DeviceJoinedPerson(joined) => {
                let (account, member) = (named(&joined.account)?, device(&joined.member_id)?);
                if self.is_person_blocked(&account) {
                    return Ok(Some(Reading::NOTHING));
                }
                self.join_person(&member, &account)?;
                self.note_joined_contacts()?;
                Reading::person(PersonEvent::ConversationRenamed {
                    from: hex::encode(member.as_bytes()),
                    to: conversation_id(&account.person_id()),
                })
            }
            Body::PersonDevicesChanged(changed) => {
                let account = named(&changed.account)?;
                self.drop_former_devices(&account)?;
                self.ask_older_devices()?;
                self.forget_own_contacts()?;
                if account.is_linked() {
                    self.follow_links_in_groups(&changed.added, &changed.removed)?;
                }
                Reading::person(PersonEvent::DevicesChanged {
                    conversation_id: conversation_id(&account.person_id()),
                    account: (&account).into(),
                    change: DeviceChange {
                        added: changed.added.iter().map(hex::encode).collect(),
                        removed: changed.removed.iter().map(hex::encode).collect(),
                        rejected: changed.rejected.iter().map(hex::encode).collect(),
                        all_replaced: changed.all_replaced,
                        this_device_removed: changed.this_device_removed,
                    },
                })
            }
            Body::DirectoryConflict(conflict) => Reading::person(PersonEvent::DirectoryConflict {
                account: (&named(&conflict.account)?).into(),
                version: conflict.version,
                quoted_by: Some(hex::encode(&conflict.quoted_by)).filter(|by| !by.is_empty()),
            }),
            Body::DeviceListWanted(wanted) => Reading::person(PersonEvent::DeviceListWanted {
                account: (&named(&wanted.account)?).into(),
            }),
            Body::DeviceMissedMessages(missed) => {
                Reading::person(PersonEvent::DeviceMissedMessages {
                    to: self.device_ref(&missed.member_id, &missed.person_id)?,
                })
            }
            Body::MessagesMissed(missed) => Reading::person(PersonEvent::MessagesMissed {
                from: self.device_ref(&missed.sender_member_id, &missed.sender_person_id)?,
                count: missed.count,
            }),
            Body::DeviceNoteReceived(note) => match &note.history {
                Some(history) => {
                    self.read_history_note(event_id, &note.sender_member_id, history)?
                }
                None => self.read_decision(event_id, note)?,
            },
            Body::LinkNoteReceived(received) => self.read_link_note(received)?,
            Body::JoinedLinkedPerson(_) => self.read_joined_linked()?,
            _ => return Ok(None),
        }))
    }

    /// Files the contact `member` under `account`, whose device it proved to
    /// be. A device no contact list has yet gets an entry with the name the
    /// user knows the person by. What the user checked about one device says
    /// nothing about another, so trust levels stay as they are.
    pub(super) fn join_person(
        &mut self,
        member: &MemberId,
        account: &AccountName,
    ) -> Result<Option<Contact>, ClientError> {
        let relationship = self.core_relationship(member)?;
        let known = self.find_by_member(member).cloned();
        let Some(mut contact) = known
            .clone()
            .or_else(|| self.listed_device(member, account))
        else {
            return Ok(None);
        };
        contact.account = Some(account.into());
        if let Some(relationship) = relationship {
            if contact.relationship == Relationship::OutgoingRequest
                && relationship == Relationship::Contact
            {
                self.tell_of_acceptance(&contact)?;
            }
            contact.relationship = relationship;
        }
        if known.as_ref() != Some(&contact) {
            match self.directory.find_mut(&contact.member_id) {
                Some(stored) => *stored = contact.clone(),
                None => self.directory.contacts.push(contact.clone()),
            }
        }
        self.mirror_relationships()?;
        self.save()?;
        self.drop_former_devices(account)?;
        Ok(Some(contact))
    }

    fn listed_device(&self, member: &MemberId, account: &AccountName) -> Option<Contact> {
        let person = self.core.person(&account.person_id()).ok()??;
        let card = person.list()?.card_of(member)?;
        let account = Account::from(account);
        let name = self
            .directory
            .contacts
            .iter()
            .find(|contact| contact.account.as_ref() == Some(&account))
            .map_or_else(
                || card::sanitize_name(card.name()),
                |contact| contact.name.clone(),
            );
        let trust = if person.is_linked() {
            TrustLevel::Unverified
        } else {
            TrustLevel::DirectoryVouched {
                directory: account.directory.clone(),
                account: account.account.clone(),
            }
        };
        Some(Contact {
            member_id: hex::encode(member.as_bytes()),
            name,
            relays: card.relay_urls().to_vec(),
            relationship: Relationship::Contact,
            trust,
            preferred_relay: None,
            account: Some(account),
        })
    }

    /// Removes the contact entries of devices the person no longer has. The
    /// last entry stays, because the user's contact is the person.
    fn drop_former_devices(&mut self, account: &AccountName) -> Result<(), ClientError> {
        let held: Vec<_> = self
            .snapshot()?
            .pairwise_contacts
            .iter()
            .map(|state| hex::encode(&state.member_id))
            .collect();
        let account = Some(Account::from(account));
        let is_theirs = |contact: &Contact| contact.account == account;
        let is_former =
            |contact: &Contact| is_theirs(contact) && !held.contains(&contact.member_id);
        let contacts = &mut self.directory.contacts;
        let before = contacts.len();
        let mut kept = contacts.iter().filter(|contact| is_theirs(contact)).count();
        contacts.retain(|contact| {
            let drop = is_former(contact) && kept > 1;
            kept -= usize::from(drop);
            !drop
        });
        if contacts.len() == before {
            return Ok(());
        }
        self.save()
    }

    /// A device by the name of the person it belongs to.
    fn device_ref(&self, member: &[u8], person: &[u8]) -> Result<ContactRef, ClientError> {
        let member = device(member)?;
        if let Some(contact) = self.find_by_member(&member) {
            return Ok(contact.into());
        }
        let person = match <[u8; 32]>::try_from(person) {
            Ok(id) => PersonId::Account(id),
            Err(_) => PersonId::Device(member),
        };
        let own = self.core.own_account()?.map(|own| own.person_id());
        let name = if own == Some(person) {
            self.directory.name.clone()
        } else {
            self.directory
                .contacts
                .iter()
                .find(|contact| contact.person_id().is_ok_and(|id| id == person))
                .map_or_else(|| card::sanitize_name(""), |contact| contact.name.clone())
        };
        Ok(ContactRef {
            member_id: hex::encode(member.as_bytes()),
            name,
            conversation_id: conversation_id(&person),
        })
    }

    /// Reads what another device of this user's sent as part of a
    /// conversation. It owes no delivery receipt.
    pub(super) fn read_own_copy(
        &mut self,
        device: &MemberId,
        conversation_id: String,
        application: proto::DirectApplication,
    ) -> Result<Reading, ClientError> {
        use proto::direct_application::Body;
        let id = application.application_id;
        let action = match application.body {
            Some(Body::Message(message)) => {
                self.accept_who_the_user_writes_to(&conversation_id)?;
                let attachments = attachments(&message.attachments);
                for attachment in &attachments {
                    self.note_used_relay(attachment.pointer().relay_url())?;
                }
                OwnAction::Message {
                    message_id: id,
                    text: card::sanitize_message(&message.text),
                    sent_at_ms: message.sender_timestamp_ms.min(now_ms()),
                    reply_quote: quote(&message.reply_snippet),
                    link_preview: message.link_preview.map(LinkPreview::from_wire),
                    attachments,
                }
            }
            Some(Body::Edit(edit)) => OwnAction::MessageEdited {
                edit_id: id,
                text: shown_edit(&edit),
                message_id: edit.message_id,
            },
            Some(Body::Deletion(deletion)) => OwnAction::MessageDeleted {
                deletion_id: id,
                message_id: deletion.message_id,
            },
            Some(Body::Reaction(reaction)) => OwnAction::Reaction {
                message_id: reaction.message_id,
                reaction: reaction.emoji.and_then(|emoji| shown_reaction(&emoji)),
            },
            Some(Body::ReadReceipt(receipt)) => {
                if let Some(person) = person_named(&conversation_id) {
                    self.note_direct_read(&person, &receipt.message_ids)?;
                }
                OwnAction::Read {
                    message_ids: receipt.message_ids,
                }
            }
            Some(Body::ScreenshotNotice(_)) => OwnAction::ScreenshotNotice { message_id: id },
            Some(Body::EphemeralState(state)) => OwnAction::EphemeralChanged {
                enabled: state.enabled,
            },
            Some(Body::RelayRecommendation(shared)) => match shareable_relays(shared.relay_urls) {
                Some(relay_urls) => OwnAction::RelayRecommendation {
                    message_id: id,
                    relay_urls,
                },
                None => return Ok(Reading::NOTHING),
            },
            _ => return Ok(Reading::NOTHING),
        };
        Ok(own_action(device, conversation_id, action))
    }

    /// Someone the user writes to on another device is a contact here as well,
    /// so the user can go on with the chat. A block made here stands.
    fn accept_who_the_user_writes_to(&mut self, conversation_id: &str) -> Result<(), ClientError> {
        let Some(id @ PersonId::Account(_)) = person_named(conversation_id) else {
            return Ok(());
        };
        let person = self.core.person(&id)?;
        let is_new = person
            .as_ref()
            .and_then(|person| person.account())
            .is_some_and(|account| {
                !self.core.is_person_contact(account) && !self.is_person_blocked(account)
            });
        if is_new {
            self.accept_person(&id)?;
        }
        Ok(())
    }

    /// Reads what another device of this user's sent this one on its own
    /// account: where it reads its mail, and that it got this device's card.
    pub(super) fn read_own_device(
        &mut self,
        device: &MemberId,
        application: proto::DirectApplication,
    ) -> Result<Reading, ClientError> {
        use proto::direct_application::Body;
        if !self.is_own_device(device)? {
            return Ok(Reading::NOTHING);
        }
        match application.body {
            Some(Body::ContactCardUpdate(update)) => {
                Ok(match self.apply_own_device_card(device, &update)? {
                    CardUpdate::Applied(_) | CardUpdate::Older => {
                        Reading::receipt_only(*device, application.application_id)
                    }
                    CardUpdate::Forged => Reading::NOTHING,
                })
            }
            Some(Body::Acknowledgement(ack)) => {
                self.card_update_delivered(&ack.message_id)?;
                Ok(Reading::NOTHING)
            }
            _ => Ok(Reading::NOTHING),
        }
    }

    pub(super) fn is_own_device(&self, member: &MemberId) -> Result<bool, ClientError> {
        let own = self.core.own_account()?;
        Ok(own.is_some() && self.core.account_of(member)? == own)
    }
}

pub(super) fn own_action(device: &MemberId, conversation_id: String, action: OwnAction) -> Reading {
    Reading::person(PersonEvent::OwnDevice {
        device: hex::encode(device.as_bytes()),
        conversation_id,
        action,
    })
}

/// The person whose conversation has this id.
pub(super) fn person_named(conversation_id: &str) -> Option<PersonId> {
    let bytes = hex::decode(conversation_id).ok()?;
    match <[u8; 32]>::try_from(bytes.as_slice()) {
        Ok(id) => Some(PersonId::Account(id)),
        Err(_) => MemberId::from_bytes(&bytes).ok().map(PersonId::Device),
    }
}

pub(super) fn named(account: &Option<proto::AccountName>) -> Result<AccountName, ClientError> {
    let account = account.as_ref().ok_or(pigeon_core::Error::Serialization)?;
    Ok(AccountName::new(&account.directory, &account.account).map_err(pigeon_core::Error::from)?)
}

fn device(member: &[u8]) -> Result<MemberId, ClientError> {
    Ok(MemberId::from_bytes(member)?)
}
