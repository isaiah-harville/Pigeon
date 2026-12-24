// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! This device's contacts, as message history keeps them.

use std::collections::HashMap;

use pigeon_core::{AccountName, Error as CoreError, MemberId, PersonId};

use crate::client::decisions::encoded_card;
use crate::client::{Client, ClientError, TrustLevel, now_ms};
use crate::directory::Account;
use crate::history::ContactFact;

impl Client {
    /// This device's contacts as history writes them. A trust level above
    /// "vouched" stays on the device that earned it (ADR 0018).
    pub(in crate::client) fn contact_facts(&self) -> Result<Vec<ContactFact>, ClientError> {
        let writer = self.member_id();
        let mailboxes: HashMap<_, _> = self
            .snapshot()?
            .pairwise_contacts
            .into_iter()
            .map(|state| (state.member_id, state.mailbox_address))
            .collect();
        let mut facts = Vec::new();
        for contact in &self.directory.contacts {
            let account = |account: &Account| (account.directory.clone(), account.account.clone());
            let vouched = match (&contact.account, &contact.trust) {
                (Some(joined), _) => Some(account(joined)),
                (None, TrustLevel::DirectoryVouched { directory, account }) => {
                    Some((directory.clone(), account.clone()))
                }
                (None, _) => self
                    .directory
                    .accounts
                    .iter()
                    .find(|binding| binding.member.member_id == contact.member_id)
                    .map(|binding| (binding.directory.clone(), binding.account.clone())),
            };
            let member = contact.member()?;
            let mailbox = mailboxes.get(member.as_bytes().as_slice()).cloned();
            facts.push(ContactFact {
                person: PersonId::Device(member),
                writer,
                updated_at_ms: 0,
                name: contact.name.clone(),
                card: mailbox.map_or_else(Vec::new, |mailbox| encoded_card(contact, mailbox)),
                blocked: false,
                vouched,
                joined: contact.account.is_some(),
            });
        }
        for blocked in &self.directory.blocked {
            let person = match &blocked.account {
                Some(account) => AccountName::new(&account.directory, &account.account)
                    .map_err(CoreError::from)?
                    .person_id(),
                None => {
                    let member = hex::decode(&blocked.member_id).unwrap_or_default();
                    PersonId::Device(MemberId::from_bytes(&member)?)
                }
            };
            facts.push(ContactFact {
                person,
                writer,
                updated_at_ms: 0,
                name: blocked.name.clone(),
                card: Vec::new(),
                blocked: true,
                vouched: None,
                joined: false,
            });
        }
        Ok(facts)
    }

    /// Tells history which contacts are devices of a person, so a chat that
    /// one of them started goes on as the chat with that person.
    pub(in crate::client) fn note_joined_contacts(&mut self) -> Result<(), ClientError> {
        let mut contacts = self.directory.contacts.iter();
        if self.history().is_none() || !contacts.any(|contact| contact.account.is_some()) {
            return Ok(());
        }
        let contacts = self.contact_facts()?;
        let me = self.member_id();
        match self.history_mut() {
            Some(history) => Ok(history.record_contacts(&me, contacts, now_ms())?),
            None => Ok(()),
        }
    }
}
