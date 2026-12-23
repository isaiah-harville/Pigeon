// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! People who use several devices (ADR 0018). A host's directory signs the list
//! of each account's devices. The host pins the directory's public key, tells
//! the client which account this device belongs to, and hands it lists.
//!
//! A list is knowledge, not an action: applying one adds no contact, raises no
//! trust level, lifts no block, and sends nothing. Each device is still a
//! contact of its own, and a message goes to the one device it is sent to.

use pigeon_core::{
    AccountName, ClientCommand, DirectoryError, MemberId, Person, PersonId, PinnedDirectory,
};

use super::{new_uuid, now_ms, Client, ClientError};

impl Client {
    /// Trusts `directory` to list devices until this client is dropped. The
    /// keys ship inside the host's app, so a host pins them each time it opens
    /// the client. Pin the old key and the next while the directory moves from
    /// one to the other.
    pub fn pin_directory(&mut self, directory: PinnedDirectory) {
        self.core.pin_directory(directory);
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

    /// The account this device belongs to, if the host has said.
    pub fn account(&self) -> Result<Option<AccountName>, ClientError> {
        Ok(self.core.own_account()?)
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
        let person = self
            .person(&list.person_id())?
            .ok_or(pigeon_core::Error::Serialization)?;
        // The core reports two lists with one version as an event as well.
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
