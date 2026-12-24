// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use sha2::{Digest, Sha256};

use super::DirectoryError;
use super::linked::LINKED_DIRECTORY;
use crate::Error;
use crate::identity::MemberId;
use crate::wire::{MEMBER_ID_BYTES, proto};

const PERSON_ID_DOMAIN: &[u8] = b"pigeon.person.v1";
pub(crate) const MAX_DIRECTORY_BYTES: usize = 64;
pub(crate) const MAX_ACCOUNT_BYTES: usize = 256;

/// An account as a host's directory names it. Both parts are compared exactly.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountName {
    directory: String,
    account: String,
}

impl AccountName {
    /// `directory` is the name users know the directory by, and never changes.
    /// `account` is its stable id for the account; people this account writes
    /// to learn it, so it should not be an email address or a phone number.
    pub fn new(directory: &str, account: &str) -> Result<Self, DirectoryError> {
        let name = Self {
            directory: plain_text(directory, "directory name", MAX_DIRECTORY_BYTES)?,
            account: plain_text(account, "account id", MAX_ACCOUNT_BYTES)?,
        };
        if name.is_linked() && !is_member_id(account) {
            return Err(DirectoryError::ReservedName);
        }
        Ok(name)
    }

    /// The person whose devices vouch for each other, `first` before the others.
    pub(crate) fn linked(first: &MemberId) -> Self {
        Self {
            directory: LINKED_DIRECTORY.to_owned(),
            account: first
                .as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        }
    }

    /// Whether this names a person whose devices vouch for each other. No
    /// directory can have an account with such a name.
    pub fn is_linked(&self) -> bool {
        self.directory == LINKED_DIRECTORY
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    pub fn account(&self) -> &str {
        &self.account
    }

    /// SHA-256 of `"pigeon.person.v1"`, the length of the directory name as a
    /// big-endian `u32`, the directory name, and the account id. No signing key
    /// is part of it, so a person outlives the directory's key.
    pub fn person_id(&self) -> PersonId {
        PersonId::Account(self.digest())
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(PERSON_ID_DOMAIN);
        hash.update((self.directory.len() as u32).to_be_bytes());
        hash.update(&self.directory);
        hash.update(&self.account);
        hash.finalize().into()
    }

    pub(crate) fn to_proto(&self) -> proto::AccountName {
        proto::AccountName {
            directory: self.directory.clone(),
            account: self.account.clone(),
        }
    }

    pub(crate) fn from_proto(name: &proto::AccountName) -> Result<Self, DirectoryError> {
        Self::new(&name.directory, &name.account)
    }
}

/// Names a person: an account of a directory, or a contact with no account,
/// who is one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PersonId {
    Account([u8; 32]),
    Device(MemberId),
}

impl PersonId {
    /// The person whose devices vouch for each other, `first` before the others.
    pub fn of_linked(first: &MemberId) -> Self {
        AccountName::linked(first).person_id()
    }

    /// 32 bytes for an account, and the 48 of its member id for a device.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Account(digest) => digest.to_vec(),
            Self::Device(member) => member.as_bytes().to_vec(),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        match <[u8; 32]>::try_from(bytes) {
            Ok(digest) => Ok(Self::Account(digest)),
            Err(_) => MemberId::from_bytes(bytes).map(Self::Device),
        }
    }
}

/// One spelling for each member id, so that a person has one name.
fn is_member_id(account: &str) -> bool {
    account.len() == 2 * MEMBER_ID_BYTES
        && account
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn plain_text(
    value: &str,
    field: &'static str,
    max_bytes: usize,
) -> Result<String, DirectoryError> {
    let valid = !value.is_empty()
        && value.len() <= max_bytes
        && value.trim() == value
        && !value.chars().any(rewrites_display);
    if valid {
        Ok(value.to_owned())
    } else {
        Err(DirectoryError::InvalidName { field, max_bytes })
    }
}

/// Control characters and bidi overrides or marks, which can rewrite a
/// terminal or make one name look like another.
pub fn rewrites_display(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_id_depends_on_where_the_directory_name_ends() {
        let id = |directory, account| AccountName::new(directory, account).unwrap().person_id();
        assert_eq!(id("Example", "ada"), id("Example", "ada"));
        assert_ne!(id("Example", "ada"), id("Example", "bob"));
        assert_ne!(id("Example", "ada"), id("Examplea", "da"));
    }
}
