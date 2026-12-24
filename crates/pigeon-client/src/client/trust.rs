// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Contacts a host's key directory vouches for (ADR 0008). A host with its own
//! accounts looks up a user's card in its directory and hands it here. That
//! is weaker than an in-person QR swap, because it trusts the host's server,
//! so such a contact is `DirectoryVouched` until the user compares safety
//! numbers, and a directory that later maps the account to another key adds
//! a separate contact and a `DirectoryKeyChanged` event instead of swapping.

use pigeon_core::{AccountName, DirectoryError};

use super::{Client, ClientError, Contact, Relationship, TrustLevel, new_uuid};
use crate::card::{self, VerifiedCard};
use crate::directory::{AccountBinding, KeyChange};
use crate::event::ContactRef;

/// Prefix of the ids of `DirectoryKeyChanged` events.
const KEY_CHANGE_EVENT: &str = "key-changed:";

/// A host key directory's claim that `account` owns the identity on a card.
#[derive(Clone, Debug)]
pub struct Attestation {
    card: VerifiedCard,
    account: AccountName,
}

impl Attestation {
    /// `card` is the encoded contact card the directory holds for `account`.
    /// `directory` is the name users know the directory by; hosts show
    /// "vouched by <directory>". `account` is the directory's stable id for
    /// the account and is compared exactly.
    pub fn new(card: &[u8], directory: &str, account: &str) -> Result<Self, ClientError> {
        let account = AccountName::new(directory, account).map_err(pigeon_core::Error::from)?;
        if account.is_linked() {
            return Err(pigeon_core::Error::from(DirectoryError::ReservedName).into());
        }
        Ok(Self {
            card: card::verify(card)?,
            account,
        })
    }

    fn level(&self) -> TrustLevel {
        TrustLevel::DirectoryVouched {
            directory: self.account.directory().to_owned(),
            account: self.account.account().to_owned(),
        }
    }
}

impl Client {
    /// Adds the contact a host key directory vouches for. The two can message
    /// directly, without a request, and a request already waiting from them
    /// is accepted. The contact's level becomes `DirectoryVouched` unless it
    /// is already higher; it never falls. If this directory vouched for a
    /// different member id under the same account before, that contact and
    /// its chat stay as they are, this one is added beside it, and
    /// `next_event` returns `DirectoryKeyChanged`. A directory cannot lift a
    /// block: vouching for a blocked member is refused.
    pub fn add_vouched_contact(
        &mut self,
        attestation: &Attestation,
    ) -> Result<Contact, ClientError> {
        let card = &attestation.card;
        if card.member_id == self.member_id() {
            return Err(ClientError::NotAllowed("that is your own card"));
        }
        let member_id = hex::encode(card.member_id.as_bytes());
        if self.is_blocked(&member_id) || self.is_person_blocked(&attestation.account) {
            return Err(ClientError::NotAllowed(
                "that member is blocked; unblock them before a directory can vouch for them",
            ));
        }
        let mut contact = match self.find_by_member(&card.member_id).cloned() {
            Some(existing) => self.vouch_for_existing(existing, card)?,
            None => self.add(card.clone(), Relationship::Contact, TrustLevel::Unverified)?,
        };
        contact.trust = contact.trust.raised_to(attestation.level());
        if let Some(stored) = self.directory.find_mut(&contact.member_id) {
            stored.trust = contact.trust.clone();
        }
        self.bind(&attestation.account, &contact);
        self.save()?;
        Ok(contact)
    }

    /// Accepts a waiting request from the vouched member and moves delivery
    /// to the relays on the directory's card.
    fn vouch_for_existing(
        &mut self,
        existing: Contact,
        card: &VerifiedCard,
    ) -> Result<Contact, ClientError> {
        let existing = if existing.relationship == Relationship::IncomingRequest {
            self.accept_quietly(&existing)?;
            Contact {
                relationship: Relationship::Contact,
                ..existing
            }
        } else {
            existing
        };
        self.refresh_relays(existing, card)
    }

    /// Records which member the directory vouched for under the account, and
    /// queues a key change when that is not the member it named before.
    fn bind(&mut self, account: &AccountName, contact: &Contact) {
        let member = ContactRef::from(contact);
        let binding = self.directory.accounts.iter_mut().find(|binding| {
            binding.directory == account.directory() && binding.account == account.account()
        });
        match binding {
            Some(binding) if binding.member.member_id == member.member_id => {
                binding.member = member;
            }
            Some(binding) => {
                let previous = std::mem::replace(&mut binding.member, member.clone());
                self.directory.key_changes.push(KeyChange {
                    event_id: format!("{KEY_CHANGE_EVENT}{}", new_uuid()),
                    directory: account.directory().to_owned(),
                    account: account.account().to_owned(),
                    previous,
                    current: member,
                });
            }
            None => self.directory.accounts.push(AccountBinding {
                directory: account.directory().to_owned(),
                account: account.account().to_owned(),
                member,
            }),
        }
    }

    /// Drops the key change acknowledged as event `id`. Returns whether `id`
    /// named one.
    pub(super) fn forget_key_change(&mut self, id: &str) -> Result<bool, ClientError> {
        if !id.starts_with(KEY_CHANGE_EVENT) {
            return Ok(false);
        }
        let before = self.directory.key_changes.len();
        self.directory
            .key_changes
            .retain(|change| change.event_id != id);
        if self.directory.key_changes.len() == before {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }
}
