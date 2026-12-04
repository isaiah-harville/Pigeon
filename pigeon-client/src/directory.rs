// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The contact directory: this user's display name and relays, and per
//! contact a name, relay hints, relationship, and whether the safety number
//! was compared, plus the members this user blocked. It is sealed under its
//! own vault label. Message history is not here; it belongs to the host.

use pigeon_core::{Error as CoreError, MemberId};
use serde::{Deserialize, Serialize};

use crate::client::ClientError;
use crate::vault::{Vault, VaultError};

const LABEL: &str = "directory";
/// The label the terminal client sealed its directory and history under
/// before history moved to the host. Read only when `directory` is missing.
const LEGACY_LABEL: &str = "app";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Relationship {
    Contact,
    OutgoingRequest,
    IncomingRequest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Contact {
    /// Hex of the contact's 48-byte member id.
    pub member_id: String,
    pub name: String,
    pub relays: Vec<String>,
    pub relationship: Relationship,
    #[serde(default)]
    pub verified: bool,
}

impl Contact {
    pub fn member(&self) -> Result<MemberId, CoreError> {
        MemberId::from_bytes(&hex::decode(&self.member_id).unwrap_or_default())
    }
}

/// A member this user blocked. The core refuses their KeyPackages; this
/// entry keeps the name so a host can list who is blocked.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Blocked {
    /// Hex of the member id.
    pub member_id: String,
    pub name: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Directory {
    pub name: String,
    pub relays: Vec<String>,
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub blocked: Vec<Blocked>,
}

impl Directory {
    /// Loads the sealed directory, falling back to the legacy label that
    /// also held history (its history is ignored here).
    pub fn load(vault: &Vault) -> Result<Self, VaultError> {
        let bytes = match vault.load(LABEL)? {
            Some(bytes) => bytes,
            None => match vault.load(LEGACY_LABEL)? {
                Some(bytes) => bytes,
                None => return Ok(Self::default()),
            },
        };
        serde_json::from_slice(&bytes).map_err(|_| VaultError::Corrupt("contact directory"))
    }

    pub fn save(&self, vault: &Vault) -> Result<(), VaultError> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(self).map_err(|_| VaultError::Corrupt("contact directory"))?,
        );
        vault.store(LABEL, &bytes)
    }

    pub fn find(&self, member: &MemberId) -> Option<&Contact> {
        let key = hex::encode(member.as_bytes());
        self.contacts
            .iter()
            .find(|contact| contact.member_id == key)
    }

    pub fn find_mut(&mut self, member_id: &str) -> Option<&mut Contact> {
        self.contacts
            .iter_mut()
            .find(|contact| contact.member_id == member_id)
    }

    /// Resolves a contact by name (exact, then prefix, case-insensitive) or
    /// by a member id hex prefix of at least six characters.
    pub fn resolve(&self, query: &str) -> Result<&Contact, ClientError> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Err(ClientError::UnknownContact(query.into()));
        }
        let exact: Vec<_> = self
            .contacts
            .iter()
            .filter(|contact| contact.name.to_lowercase() == needle)
            .collect();
        let candidates: Vec<_> = if exact.is_empty() {
            self.contacts
                .iter()
                .filter(|contact| {
                    contact.name.to_lowercase().starts_with(&needle)
                        || (needle.len() >= 6 && contact.member_id.starts_with(&needle))
                })
                .collect()
        } else {
            exact
        };
        match candidates.as_slice() {
            [one] => Ok(one),
            [] => Err(ClientError::UnknownContact(query.into())),
            _ => Err(ClientError::Ambiguous(query.into())),
        }
    }
}
