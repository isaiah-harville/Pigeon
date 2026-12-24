// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! People who use several devices. The host's directory signs a list of each
//! account's devices, and the host hands the lists to this client. People are
//! named by person id, which is also their conversation id.

use pigeon_client::card::sanitize_name;
use pigeon_client::client::{Client, ClientError};
use pigeon_client::directory::{Account, conversation_id};
use pigeon_core::{MemberId, PersonId, SigningPublicKey};

use super::{DirectoryAccount, MemberRef, MessagingClient, MessagingError};

/// The directory whose device lists this client takes. The app ships its name
/// and public keys.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct PinnedDirectory {
    pub name: String,
    /// One ML-DSA-65 public key of 1,952 bytes, or two, the old one first,
    /// while the directory moves from one to the other.
    pub keys: Vec<Vec<u8>>,
}

/// Someone this client knows, and their devices.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub person_id: String,
    /// Absent for a contact with no account, who is one device or linked
    /// several.
    pub account: Option<DirectoryAccount>,
    /// The devices that get what is sent to this person, oldest first, and
    /// then the rejected ones.
    pub devices: Vec<PersonDevice>,
    /// The user compared safety numbers with every device that gets messages.
    /// A device added later makes it false again.
    pub is_verified: bool,
    /// Absent until the client was given a list for the account, and for linked
    /// devices.
    pub list: Option<DeviceListInfo>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct PersonDevice {
    pub member_id: String,
    /// The name on the device's card, or empty when this client has no card.
    pub name: String,
    /// The list version that added the device, or absent with no `list`.
    pub added_version: Option<u64>,
    /// The device named the account itself. Until then its messages do not
    /// count as this person's.
    pub is_confirmed: bool,
    /// An older device of the person called it not theirs. It gets no
    /// messages.
    pub is_rejected: bool,
}

/// The device list held for an account. Two lists with the same version and
/// different digests mean the directory signed both.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct DeviceListInfo {
    pub version: u64,
    pub issued_at_ms: i64,
    /// Hex of the SHA-256 of the signed body.
    pub digest: String,
}

/// Names a directory's public key as `signer` in `GroupHeld` and `HeldChange`
/// does, in hex.
#[uniffi::export]
pub fn directory_key_id(key: Vec<u8>) -> Result<String, MessagingError> {
    let key = public_key(&key)?;
    Ok(hex::encode(pigeon_core::PinnedDirectory::key_id(&key)))
}

#[uniffi::export]
impl DirectoryAccount {
    /// The id of the person with this account, for `person`, `add_person`, and
    /// every call that sends.
    pub fn person_id(&self) -> Result<String, MessagingError> {
        let account = Account {
            directory: self.directory.clone(),
            account: self.account.clone(),
        };
        let id = account.person_id().map_err(ClientError::from)?;
        Ok(conversation_id(&id))
    }
}

#[uniffi::export]
impl MemberRef {
    /// Whom to show it as and count it for: the person if known, or else the
    /// device.
    pub fn author(&self) -> String {
        pigeon_client::event::MemberRef::from(self.clone())
            .author()
            .to_owned()
    }
}

#[uniffi::export]
impl MessagingClient {
    /// Trusts `directory` to list devices until this client is closed. Call it
    /// each time you open the client, before `start`.
    pub fn pin_directory(&self, directory: PinnedDirectory) -> Result<(), MessagingError> {
        let keys = directory
            .keys
            .iter()
            .map(|key| public_key(key))
            .collect::<Result<_, _>>()?;
        let pinned = pigeon_core::PinnedDirectory::new(&directory.name, keys)
            .map_err(|error| ClientError::from(pigeon_core::Error::from(error)))?;
        self.change(|client| {
            client.pin_directory(pinned);
            Ok(())
        })
    }

    /// Says that this device belongs to `account` of the pinned directory.
    /// Everyone this device writes to learns the account id, so use a stable
    /// id and not an email address. Saying it again does nothing. An identity
    /// never moves to another account.
    pub fn set_account(&self, account: String) -> Result<(), MessagingError> {
        self.change(|client| client.set_account(&account))
    }

    /// The account this device belongs to, once `set_account` said so.
    pub fn account(&self) -> Result<Option<DirectoryAccount>, MessagingError> {
        self.read(|client| Ok(client.account()?.map(|name| Account::from(&name).into())))
    }

    /// Takes a signed device list from your directory and returns the person it
    /// is about. It adds no contact and sends nothing. Fails with `Untrusted`
    /// when no pinned key signed it, and with `Outdated` when the client holds a
    /// newer one. The list already held is accepted and changes nothing.
    pub fn apply_device_list(&self, signed_list: Vec<u8>) -> Result<Person, MessagingError> {
        self.change(|client| {
            let person = client.apply_device_list(&signed_list)?;
            record(client, &person)
        })
    }

    /// Someone this client knows, by person id or, for someone with no account,
    /// by member id. Absent when it holds no list for the account.
    pub fn person(&self, person_id: String) -> Result<Option<Person>, MessagingError> {
        self.read(|client| {
            let person = client.person(&recipient(&person_id)?)?;
            person.map(|person| record(client, &person)).transpose()
        })
    }

    /// Makes the person a contact, so a message reaches every device on their
    /// list. Apply the list first. No message request is needed: you looked them
    /// up in your directory because the user asked for them. Each of their
    /// devices joins `contacts` once it has written back.
    pub fn add_person(&self, person_id: String) -> Result<Person, MessagingError> {
        self.change(|client| {
            let person = client.add_person(&recipient(&person_id)?)?;
            record(client, &person)
        })
    }

    /// `remove_contact` for every device of the person.
    pub fn remove_person(&self, person_id: String) -> Result<(), MessagingError> {
        self.change(|client| client.remove_person(&recipient(&person_id)?))
    }

    /// Blocks every device the person has or will have. The blocked list shows
    /// `name`.
    pub fn block_person(&self, person_id: String, name: String) -> Result<(), MessagingError> {
        self.change(|client| client.block_person(&recipient(&person_id)?, &name))
    }

    /// "Not mine": says that a device listed under this user's account is not
    /// theirs. This device stops writing to it, and the user's other devices and
    /// contacts do the same. Refused unless this device was on the account
    /// first.
    pub fn reject_device(&self, member_id: String) -> Result<(), MessagingError> {
        self.change(|client| match recipient(&member_id)? {
            PersonId::Device(device) => client.reject_device(&device),
            PersonId::Account(_) => Err(ClientError::UnknownContact(member_id)),
        })
    }

    /// The accounts, of the recipient and of this user, whose list the client
    /// has not been given for 24 hours. Fetch them and call `apply_device_list`
    /// before you send, and send anyway when your directory cannot be reached.
    /// `id` is a person id or a contact's member id.
    pub fn lists_to_refresh(&self, id: String) -> Result<Vec<DirectoryAccount>, MessagingError> {
        self.read(|client| {
            let accounts = client.lists_to_refresh(&recipient(&id)?)?;
            Ok(accounts
                .iter()
                .map(|name| Account::from(name).into())
                .collect())
        })
    }
}

fn public_key(bytes: &[u8]) -> Result<SigningPublicKey, MessagingError> {
    SigningPublicKey::from_bytes(bytes).map_err(|_| MessagingError::Invalid {
        message: "a directory key must be an ML-DSA-65 public key of 1952 bytes".into(),
    })
}

pub(super) fn recipient(id: &str) -> Result<PersonId, ClientError> {
    hex::decode(id)
        .ok()
        .and_then(|bytes| PersonId::from_bytes(&bytes).ok())
        .ok_or_else(|| ClientError::UnknownContact(id.to_owned()))
}

fn record(client: &Client, person: &pigeon_core::Person) -> Result<Person, ClientError> {
    let held = person.list();
    let signed = held.filter(|_| !person.is_linked());
    let device = |member: &MemberId, is_rejected: bool| {
        let member_id = hex::encode(member.as_bytes());
        let listed = held.and_then(|held| {
            let mut devices = held.list().devices().iter();
            devices.find(|device| device.member_id() == *member)
        });
        let contact = client
            .contacts()
            .iter()
            .find(|contact| contact.member_id == member_id);
        PersonDevice {
            name: listed
                .map(|device| sanitize_name(device.card.name()))
                .or_else(|| Some(contact?.name.clone()))
                .unwrap_or_default(),
            added_version: listed
                .filter(|_| signed.is_some())
                .map(|device| device.added_version),
            is_confirmed: person.speaks_through(member),
            is_rejected,
            member_id,
        }
    };
    let effective = person.effective_devices();
    let rejected = held
        .into_iter()
        .flat_map(|held| held.list().devices())
        .map(|device| device.member_id())
        .filter(|member| !effective.contains(member));
    Ok(Person {
        person_id: conversation_id(&person.id()),
        account: person
            .account()
            .filter(|name| !name.is_linked())
            .map(|name| Account::from(name).into()),
        devices: effective
            .iter()
            .map(|member| device(member, false))
            .chain(rejected.map(|member| device(&member, true)))
            .collect(),
        is_verified: client.is_verified(&person.id())?,
        list: signed.map(|held| DeviceListInfo {
            version: held.list().version(),
            issued_at_ms: held.list().issued_at_ms(),
            digest: hex::encode(held.digest()),
        }),
    })
}
