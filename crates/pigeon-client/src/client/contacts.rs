// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Adding contacts, message requests, and blocking. The core enforces both: it caps waiting
//! requests and drops a blocked member's KeyPackages. The directory mirrors
//! them so a host can list requests and blocked members by name.

use std::collections::HashMap;

use pigeon_core::{AccountName, MemberId, wire_proto as proto};

use super::{Client, ClientError, Contact, Relationship, TrustLevel, new_uuid};
use crate::card::{self, VerifiedCard};
use crate::directory::{Account, Blocked, ContactChange};

/// The chat with one contact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chat {
    /// It has formed on this device. Until then what this user sends waits
    /// for the contact's app to answer, which can take days.
    pub open: bool,
    /// This user's introduction went out, and the core takes no more messages
    /// until the contact accepts. Only for a request of this user's.
    pub introduction_sent: bool,
}

impl Client {
    /// Adds a contact from a card. `mutual` means both sides added each other
    /// in person (QR swap), can message freely, and are verified in person;
    /// otherwise this is an unverified message request the other side must
    /// accept. Adding a known contact's card refreshes its relays only.
    pub fn add_contact(&mut self, input: &str, mutual: bool) -> Result<Contact, ClientError> {
        let verified = card::verify(&card::decode_input(input)?)?;
        if verified.member_id == self.member_id() {
            return Err(ClientError::NotAllowed("that is your own card"));
        }
        self.refuse_blocked_person(&verified.member_id)?;
        if let Some(existing) = self.find_by_member(&verified.member_id).cloned() {
            return self.refresh_relays(existing, &verified);
        }
        let relationship = if mutual {
            Relationship::Contact
        } else {
            Relationship::OutgoingRequest
        };
        let trust = if mutual {
            TrustLevel::VerifiedInPerson
        } else {
            TrustLevel::Unverified
        };
        self.add(verified, relationship, trust)
    }

    /// Adds a new contact. When their KeyPackage arrived first, the core
    /// holds them as a waiting request. Both sides then chose each other, so
    /// adding them accepts it, as the app does, also when `relationship` asks
    /// for a request of this user's own.
    pub(super) fn add(
        &mut self,
        card: VerifiedCard,
        relationship: Relationship,
        trust: TrustLevel,
    ) -> Result<Contact, ClientError> {
        let member = card.member_id;
        let contact = Contact {
            member_id: hex::encode(member.as_bytes()),
            name: card.name,
            relays: card.relay_urls,
            relationship,
            trust,
            preferred_relay: None,
            account: None,
        };
        self.change_contact(ContactChange::Add {
            contact: contact.clone(),
            card: card.encoded,
        })?;
        let added = self.find_by_member(&member).cloned().unwrap_or(contact);
        if added.relationship == Relationship::IncomingRequest {
            self.accept_quietly(&added)?;
            return Ok(Contact {
                relationship: Relationship::Contact,
                ..added
            });
        }
        Ok(added)
    }

    /// A contact's newer card moves where we deliver to them. Name, trust,
    /// and relationship stay as they are.
    pub(super) fn refresh_relays(
        &mut self,
        existing: Contact,
        card: &VerifiedCard,
    ) -> Result<Contact, ClientError> {
        let registered = self.core_relationship(&card.member_id)?.is_some();
        if registered && existing.relays == card.relay_urls {
            return Ok(existing);
        }
        let refreshed = Contact {
            relays: card.relay_urls.clone(),
            preferred_relay: existing
                .preferred_relay
                .filter(|preferred| card.relay_urls.contains(preferred)),
            ..existing
        };
        self.register_in_core(&new_uuid(), card, refreshed.relationship)?;
        if let Some(stored) = self.directory.find_mut(&refreshed.member_id) {
            *stored = refreshed.clone();
        }
        self.save()?;
        Ok(refreshed)
    }

    /// `id` is fresh for each registration: after a block or decline the
    /// same card must register again and send a fresh KeyPackage, not replay
    /// the first.
    pub(super) fn register_in_core(
        &mut self,
        id: &str,
        card: &VerifiedCard,
        relationship: Relationship,
    ) -> Result<(), ClientError> {
        let relay_url = card.relay_urls.first().cloned().unwrap_or_default();
        self.execute_proto(
            format!("register-pairwise-contact:{id}"),
            proto::client_command::Body::RegisterPairwiseContact(proto::RegisterPairwiseContact {
                contact_card: card.encoded.clone(),
                relay_url,
                relationship: match relationship {
                    Relationship::Contact => proto::PairwiseRelationship::Contact,
                    Relationship::OutgoingRequest => proto::PairwiseRelationship::OutgoingRequest,
                    Relationship::IncomingRequest => proto::PairwiseRelationship::IncomingRequest,
                } as i32,
                own_relay_urls: self.advertised_relays(),
            }),
        )
    }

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
            .any(|blocked| blocked.covers(member_id))
    }

    /// Whether every device of `account` is blocked, listed now or later.
    pub(super) fn is_person_blocked(&self, account: &AccountName) -> bool {
        let account = Account::from(account);
        self.directory
            .blocked
            .iter()
            .any(|blocked| blocked.account.as_ref() == Some(&account))
    }

    /// Refuses to add a device of a blocked person: the user chose to hear
    /// from none of them, so lifting that takes [`Client::unblock`].
    pub(super) fn refuse_blocked_person(&self, member: &MemberId) -> Result<(), ClientError> {
        let member_id = hex::encode(member.as_bytes());
        let is_blocked = self
            .directory
            .blocked
            .iter()
            .any(|blocked| blocked.account.is_some() && blocked.covers(&member_id));
        if is_blocked {
            return Err(ClientError::NotAllowed(
                "that is a device of someone you blocked; unblock them first",
            ));
        }
        Ok(())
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
        self.change_contact(ContactChange::Remove {
            account: self.account_behind(&contact.member_id)?,
            member_id: contact.member_id,
            declines: true,
        })
        .map(drop)
    }

    /// Forgets an accepted contact, or one this user asked, and the chat with
    /// them on every device they have, without telling them. Unlike [`Client::block`], a request they
    /// send later arrives. Groups they share with this user stay as they are.
    pub fn remove_contact(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let contact = self.known(contact)?;
        self.change_contact(ContactChange::Remove {
            account: self.account_behind(&contact.member_id)?,
            member_id: contact.member_id,
            declines: false,
        })
        .map(drop)
    }

    /// Turns a contact into a message request of this user's, for someone who
    /// was scanned in person and has not scanned this user back. The first
    /// message to them then introduces this user. How the contact was verified
    /// stays as it is.
    pub fn make_request(&mut self, contact: &Contact) -> Result<(), ClientError> {
        let known = self.known(contact)?;
        if known.relationship != Relationship::Contact || known.account.is_some() {
            return Err(ClientError::NotAllowed(
                "only an accepted contact with no account can be asked again",
            ));
        }
        self.change_contact(ContactChange::Request {
            member_id: contact.member_id.clone(),
        })
        .map(drop)
    }

    /// Delivers to `relay` first, one of the relays on the contact's card. The
    /// others still get what it does not take soon. `None` treats them alike.
    /// It is forgotten when the contact's card no longer names it.
    pub fn set_preferred_relay(
        &mut self,
        contact: &Contact,
        relay: Option<&str>,
    ) -> Result<(), ClientError> {
        let mut current = self.known(contact)?;
        if let Some(relay) = relay {
            if !current.relays.iter().any(|known| known == relay) {
                return Err(ClientError::NotAllowed(
                    "choose one of the relays on the contact's card",
                ));
            }
        }
        current.preferred_relay = relay.map(str::to_owned);
        *self.listed(&contact.member_id)? = current;
        self.save()
    }

    /// Every contact's chat, by member id.
    pub fn chats(&self) -> Result<HashMap<String, Chat>, ClientError> {
        let states = self.snapshot()?.pairwise_contacts.into_iter();
        Ok(states
            .map(|state| {
                (
                    hex::encode(&state.member_id),
                    Chat {
                        open: state.established,
                        introduction_sent: state.introduction_sent,
                    },
                )
            })
            .collect())
    }

    /// The account a device proved to be one of, also when the host has not
    /// read the event that says so. This user's own does not count.
    fn account_behind(&self, member_id: &str) -> Result<Option<Account>, ClientError> {
        let contact = self.directory.contact(member_id);
        if let Some(account) = contact.and_then(|contact| contact.account.clone()) {
            return Ok(Some(account));
        }
        let Ok(member) = MemberId::from_bytes(&hex::decode(member_id).unwrap_or_default()) else {
            return Ok(None);
        };
        let own = self.core.own_account()?;
        let account = self.core.account_of(&member)?;
        Ok(account
            .filter(|account| Some(account) != own.as_ref())
            .map(|account| (&account).into()))
    }

    fn known(&self, contact: &Contact) -> Result<Contact, ClientError> {
        self.find_by_member(&contact.member()?)
            .cloned()
            .ok_or_else(|| ClientError::UnknownContact(contact.name.clone()))
    }

    /// Blocks a contact or a requester, with every device they have or will
    /// have when they have an account: the chat is dropped, anything of
    /// theirs the host has not acknowledged is dropped, and the core refuses
    /// every later KeyPackage of theirs, so they cannot open a chat again.
    /// Their frames on the relay are consumed, so they cannot fill the
    /// mailbox. Blocking twice is a no-op.
    pub fn block(&mut self, contact: &Contact) -> Result<(), ClientError> {
        self.block_member(&contact.member_id, &contact.name)
    }

    /// [`Client::block`] for anyone, such as a member of a shared group who is
    /// not a contact. `name` is what the blocked list shows.
    pub fn block_member(&mut self, member_id: &str, name: &str) -> Result<(), ClientError> {
        if member_id == hex::encode(self.member_id().as_bytes()) {
            return Err(ClientError::NotAllowed("you cannot block yourself"));
        }
        self.change_contact(ContactChange::Block {
            member_id: member_id.to_owned(),
            name: card::sanitize_name(name),
            account: self.account_behind(member_id)?,
        })
        .map(drop)
    }

    /// Lifts a block. No chat opens until one side sends a fresh KeyPackage;
    /// adding their card does both at once.
    pub fn unblock(&mut self, blocked: &Blocked) -> Result<(), ClientError> {
        self.change_contact(ContactChange::Unblock {
            member_id: blocked.member_id.clone(),
            account: blocked.account.clone(),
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
