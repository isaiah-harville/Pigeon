// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! People who use several devices (ADR 0018). A host's directory signs the list
//! of each account's devices. The host pins the directory's public key, tells
//! the client which account this device belongs to, and hands it lists.
//!
//! A list is knowledge, not an action: applying one adds no contact, raises no
//! trust level, lifts no block, and sends nothing. Once a contact has proved to
//! be a device of an account, or the host added the person, a message goes to
//! every device on their list, and a copy to this user's own other devices.

use pigeon_core::{
    AccountName, ClientCommand, DirectoryError, MemberId, Person, PersonId, PinnedDirectory,
};

use super::{Client, ClientError, Recipient, TrustLevel, card, new_uuid, now_ms};
use crate::directory::{Account, ContactChange, conversation_id};
use crate::event::{Event, EventBody, PersonEvent};

/// A device list older than this is fetched again before a message, so a new
/// device waits at most this long to be written to by someone it never wrote
/// to itself.
const LIST_LIFETIME_MS: i64 = 24 * 3600 * 1000;

/// Prefix of the ids of the `DeviceListWanted` events the client raises.
const LIST_WANTED_EVENT: &str = "list-wanted:";

impl Client {
    /// Trusts `directory` to list devices until this client is dropped. The
    /// keys ship inside the host's app, so a host pins them each time it opens
    /// the client. Pin the old key and the next while the directory moves from
    /// one to the other.
    pub fn pin_directory(&mut self, directory: PinnedDirectory) {
        self.core.pin_directory(directory);
        self.held_groups.clear();
    }

    /// Says that this device belongs to `account` of the pinned directory.
    /// Every contact this device writes to learns the account id, so it should
    /// be a stable id and not an email address. A device names its account
    /// itself because a list may not: anyone could have this device's card
    /// listed under theirs. Saying it again does nothing, and an identity never
    /// moves to another account.
    pub fn set_account(&mut self, account: &str) -> Result<(), ClientError> {
        self.execute(ClientCommand::set_own_account(
            format!("set-account:{}", new_uuid()),
            account,
        )?)
    }

    /// The account this device belongs to, if the host has said. Linked devices
    /// have none: see [`Client::linked_devices`].
    pub fn account(&self) -> Result<Option<AccountName>, ClientError> {
        Ok(self.core.own_account()?.filter(|own| !own.is_linked()))
    }

    /// Takes an encoded device list from the host's directory and returns the
    /// person it is about. A list is refused when no pinned key signed it, when
    /// it is older than the one held, or when it differs from the one held with
    /// the same version. The list already held is accepted and changes nothing.
    pub fn apply_device_list(&mut self, signed_list: &[u8]) -> Result<Person, ClientError> {
        let list = self
            .core
            .pinned_directory()?
            .verify(signed_list)
            .map_err(pigeon_core::Error::from)?;
        self.execute(ClientCommand::apply_device_list(
            format!("apply-device-list:{}", new_uuid()),
            signed_list.to_vec(),
            self.vouched_member(&list.person_id()),
            now_ms(),
        )?)?;
        self.lists_wanted
            .retain(|(_, account)| account.person_id() != list.person_id());
        self.accept_awaited_person(list.list().account())?;
        self.note_relays()?;
        self.ask_older_devices()?;
        let person = self
            .person(&list.person_id())?
            .ok_or(pigeon_core::Error::Serialization)?;
        if person
            .list()
            .is_some_and(|held| held.digest() != list.digest())
        {
            let version = list.list().version();
            return Err(pigeon_core::Error::from(DirectoryError::Conflict { version }).into());
        }
        Ok(person)
    }

    /// Someone this client knows, with their devices: an account it holds a
    /// list for, an account its directory vouched for with no list yet, or a
    /// contact with no account. The last two are one device.
    pub fn person(&self, id: &PersonId) -> Result<Option<Person>, ClientError> {
        if let Some(person) = self.core.person(id)? {
            return Ok(Some(person));
        }
        Ok(self
            .vouched_accounts()
            .find(|(account, _)| account.person_id() == *id)
            .map(|(account, member)| Person::vouched(account, member)))
    }

    /// Makes the person a contact, so a message reaches every device on the list
    /// held for them. The host looked them up in its directory and the user
    /// asked for them, so no message request is needed. Each of their devices
    /// joins [`Client::contacts`] once it has written back.
    pub fn add_person(&mut self, id: &PersonId) -> Result<Person, ClientError> {
        let person = self
            .core
            .person(id)?
            .ok_or(pigeon_core::Error::from(DirectoryError::NoList))?;
        let account = person
            .account()
            .ok_or_else(|| ClientError::UnknownContact(conversation_id(id)))?;
        let is_new = !self.core.is_person_contact(account);
        self.accept_person(id)?;
        if is_new {
            self.tell_of_person(account)?;
        }
        Ok(person)
    }

    pub(super) fn accept_person(&mut self, id: &PersonId) -> Result<(), ClientError> {
        self.execute(ClientCommand::add_person(
            format!("add-person:{}", new_uuid()),
            *id,
        )?)
    }

    /// Adds someone the user added on another device, now that their list is
    /// here.
    fn accept_awaited_person(&mut self, account: &AccountName) -> Result<(), ClientError> {
        let awaited = Account::from(account);
        if !self.directory.awaited_persons.contains(&awaited) {
            return Ok(());
        }
        if !self.is_person_blocked(account) {
            self.accept_person(&account.person_id())?;
        }
        self.directory
            .awaited_persons
            .retain(|account| *account != awaited);
        self.save()
    }

    /// Forgets the person and every device's chat, as
    /// [`Client::remove_contact`] does.
    pub fn remove_person(&mut self, id: &PersonId) -> Result<(), ClientError> {
        let (member_id, account) = self.person_named_by(id)?;
        self.change_contact(ContactChange::Remove {
            member_id,
            account: Some(account),
            declines: false,
        })
        .map(drop)
    }

    /// Blocks every device the person has or will have, as [`Client::block`]
    /// does. The blocked list shows `name`.
    pub fn block_person(&mut self, id: &PersonId, name: &str) -> Result<(), ClientError> {
        let (member_id, account) = self.person_named_by(id)?;
        self.change_contact(ContactChange::Block {
            member_id,
            name: card::sanitize_name(name),
            account: Some(account),
        })
        .map(drop)
    }

    /// One of the person's devices, and their account.
    fn person_named_by(&self, id: &PersonId) -> Result<(String, Account), ClientError> {
        let unknown = || ClientError::UnknownContact(conversation_id(id));
        let person = self.person(id)?.ok_or_else(unknown)?;
        let account = Account::from(person.account().ok_or_else(unknown)?);
        let known = self
            .directory
            .contacts
            .iter()
            .find(|contact| contact.account.as_ref() == Some(&account))
            .map(|contact| contact.member_id.clone());
        let listed = || person.effective_devices().first().copied();
        let member_id = known
            .or_else(|| listed().map(|device| hex::encode(device.as_bytes())))
            .unwrap_or_default();
        Ok((member_id, account))
    }

    /// "Not mine": says that `device`, listed under this user's account, is not
    /// theirs. This device stops writing to it and tells the user's other
    /// devices and their contacts, who do the same. Only a device the account
    /// had first can say it, so a newer one cannot throw out the others.
    pub fn reject_device(&mut self, device: &MemberId) -> Result<(), ClientError> {
        self.execute(ClientCommand::reject_device(
            format!("reject-device:{}", new_uuid()),
            *device,
        )?)
    }

    /// Whether the user compared safety numbers with every device the person
    /// has. A device they add later makes it false again.
    pub fn is_verified(&self, id: &PersonId) -> Result<bool, ClientError> {
        let devices = self
            .person(id)?
            .map(|person| person.effective_devices())
            .unwrap_or_default();
        Ok(!devices.is_empty()
            && devices.iter().all(|device| {
                self.find_by_member(device)
                    .is_some_and(|contact| contact.trust == TrustLevel::VerifiedInPerson)
            }))
    }

    /// The accounts, of `recipient` and of this user, whose device list the
    /// client has not been given in the last 24 hours. A host fetches them and
    /// calls [`Client::apply_device_list`] before it sends, without holding the
    /// message up when its directory cannot be reached. A send also raises
    /// `DeviceListWanted` for each.
    pub fn lists_to_refresh(
        &self,
        recipient: &impl Recipient,
    ) -> Result<Vec<AccountName>, ClientError> {
        let theirs = match recipient.recipient()? {
            PersonId::Device(member) => self.core.account_of(&member)?,
            person => self
                .core
                .person(&person)?
                .and_then(|person| person.account().cloned()),
        };
        if self.core.pinned_directory().is_err() {
            return Ok(Vec::new());
        }
        let oldest = now_ms() - LIST_LIFETIME_MS;
        let own = self.core.own_account()?;
        let mut accounts: Vec<_> = theirs.into_iter().chain(own).collect();
        accounts.dedup();
        accounts.retain(|account| {
            let given = self.core.list_refreshed_at_ms(account);
            !account.is_linked() && given.is_none_or(|given| given < oldest)
        });
        Ok(accounts)
    }

    /// Asks the host for each list a message to `recipient` could use.
    pub(super) fn want_lists(&mut self, recipient: &PersonId) -> Result<(), ClientError> {
        for account in self.lists_to_refresh(recipient)? {
            self.want_list(&account);
        }
        Ok(())
    }

    /// Asks once a day: a host whose directory is down hears of it with the
    /// next message after that.
    pub(super) fn want_list(&mut self, account: &AccountName) {
        let person = conversation_id(&account.person_id());
        let day = now_ms() / LIST_LIFETIME_MS;
        let id = format!("{LIST_WANTED_EVENT}{person}:{day}");
        let is_known = self.acked.contains(&id);
        if !is_known && !self.lists_wanted.iter().any(|(wanted, _)| *wanted == id) {
            self.lists_wanted.push((id, account.clone()));
        }
    }

    pub(super) fn next_wanted_list(&self) -> Option<Event> {
        self.lists_wanted.first().map(|(id, account)| Event {
            id: id.clone(),
            body: EventBody::Person(PersonEvent::DeviceListWanted {
                account: account.into(),
            }),
        })
    }

    /// Drops the request acknowledged as event `id`. Returns whether `id` named
    /// one.
    pub(super) fn forget_wanted_list(&mut self, id: &str) -> bool {
        let before = self.lists_wanted.len();
        self.lists_wanted.retain(|(wanted, _)| wanted != id);
        let found = self.lists_wanted.len() != before;
        if found {
            self.acked.insert(id.to_owned());
        }
        found
    }

    fn vouched_member(&self, id: &PersonId) -> Option<MemberId> {
        self.vouched_accounts()
            .find(|(account, _)| account.person_id() == *id)
            .map(|(_, member)| member)
    }

    /// The member [`Client::add_vouched_contact`] last named for each account.
    fn vouched_accounts(&self) -> impl Iterator<Item = (AccountName, MemberId)> + '_ {
        self.directory.accounts.iter().filter_map(|binding| {
            let account = AccountName::new(&binding.directory, &binding.account).ok()?;
            let member = hex::decode(&binding.member.member_id).ok()?;
            Some((account, MemberId::from_bytes(&member).ok()?))
        })
    }
}
