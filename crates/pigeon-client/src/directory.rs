// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The contact directory: this user's display name and relays, and per
//! contact a name, relay hints, relationship, and trust level, plus the
//! members this user blocked, the accounts host key directories vouched for,
//! and key changes the host has not acknowledged. It is sealed under its own
//! vault label. Message history is not here; it belongs to the host.

use pigeon_core::{AccountName, Error as CoreError, MemberId, PersonId};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::client::ClientError;
use crate::event::ContactRef;
use crate::vault::{Vault, VaultError};

pub(crate) const LABEL: &str = "directory";
/// The label the terminal client sealed its directory and history under
/// before history moved to the host. Read only when `directory` is missing.
const LEGACY_LABEL: &str = "app";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Relationship {
    Contact,
    OutgoingRequest,
    IncomingRequest,
}

/// Why this user believes a contact's key is theirs. A level only rises,
/// and only through a deliberate step: a host vouching, or the user marking
/// the safety number compared. See ADR 0008.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum TrustLevel {
    /// A card from a link, or a stranger's message request.
    Unverified,
    /// A host's key directory mapped `account` to this member id. It is as
    /// strong as the host's server, so a host shows "vouched by <directory>".
    DirectoryVouched { directory: String, account: String },
    /// A mutual QR swap, or a safety number compared and marked.
    VerifiedInPerson,
}

impl TrustLevel {
    fn rank(&self) -> u8 {
        match self {
            Self::Unverified => 0,
            Self::DirectoryVouched { .. } => 1,
            Self::VerifiedInPerson => 2,
        }
    }

    /// The higher of the two levels; on a tie, the current one.
    pub(crate) fn raised_to(self, other: Self) -> Self {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}

/// An account of a host's directory, whose device lists name the devices of
/// one person (ADR 0018).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub directory: String,
    pub account: String,
}

impl Account {
    pub fn name(&self) -> Result<AccountName, CoreError> {
        Ok(AccountName::new(&self.directory, &self.account)?)
    }

    pub fn person_id(&self) -> Result<PersonId, CoreError> {
        Ok(self.name()?.person_id())
    }
}

impl From<&AccountName> for Account {
    fn from(name: &AccountName) -> Self {
        Self {
            directory: name.directory().to_owned(),
            account: name.account().to_owned(),
        }
    }
}

/// The key a host files a 1:1 conversation under: hex of the person id, or of
/// the member id for someone who is one device with no account.
pub fn conversation_id(person: &PersonId) -> String {
    match person {
        PersonId::Account(id) => hex::encode(id),
        PersonId::Device(member) => hex::encode(member.as_bytes()),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(from = "StoredContact")]
pub struct Contact {
    /// Hex of the contact's 48-byte member id.
    pub member_id: String,
    pub name: String,
    pub relays: Vec<String>,
    pub relationship: Relationship,
    pub trust: TrustLevel,
    /// The one of `relays` this user chose to deliver to first.
    pub preferred_relay: Option<String>,
    /// The account this device proved to belong to. Contacts with one account
    /// are the devices of one person, and what is sent to one of them reaches
    /// all of them.
    pub account: Option<Account>,
}

/// A contact as sealed by any build: before trust levels, a directory held
/// `verified: bool`, set by an in-person swap or a compared safety number.
#[derive(Deserialize)]
struct StoredContact {
    member_id: String,
    name: String,
    relays: Vec<String>,
    relationship: Relationship,
    #[serde(default)]
    trust: Option<TrustLevel>,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    preferred_relay: Option<String>,
    #[serde(default)]
    account: Option<Account>,
}

impl From<StoredContact> for Contact {
    fn from(stored: StoredContact) -> Self {
        let trust = stored.trust.unwrap_or(if stored.verified {
            TrustLevel::VerifiedInPerson
        } else {
            TrustLevel::Unverified
        });
        Self {
            member_id: stored.member_id,
            name: stored.name,
            relays: stored.relays,
            relationship: stored.relationship,
            trust,
            preferred_relay: stored.preferred_relay,
            account: stored.account,
        }
    }
}

impl Contact {
    pub fn member(&self) -> Result<MemberId, CoreError> {
        MemberId::from_bytes(&hex::decode(&self.member_id).unwrap_or_default())
    }

    /// The person this contact is, or is a device of.
    pub fn person_id(&self) -> Result<PersonId, CoreError> {
        match &self.account {
            Some(account) => account.person_id(),
            None => Ok(PersonId::Device(self.member()?)),
        }
    }

    /// The key a host files the conversation with this contact under.
    pub fn conversation_id(&self) -> String {
        self.person_id()
            .map_or_else(|_| self.member_id.clone(), |id| conversation_id(&id))
    }

    /// The relays on the contact's card, the preferred one first.
    pub fn relays_in_order(&self) -> Vec<String> {
        let mut relays = self.relays.clone();
        relays.sort_by_key(|relay| Some(relay) != self.preferred_relay.as_ref());
        relays
    }
}

/// Someone this user blocked. The core refuses their KeyPackages; this
/// entry keeps the name so a host can list who is blocked.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Blocked {
    /// Hex of the member id.
    pub member_id: String,
    pub name: String,
    /// Set when the block covers every device the account has or will have.
    #[serde(default)]
    pub account: Option<Account>,
    /// The account's devices this user knew, by member id. What they write in
    /// a shared group counts as blocked too.
    #[serde(default)]
    pub devices: Vec<String>,
}

impl Blocked {
    /// The key of the conversation with whom the block covers. No two blocks
    /// have the same one.
    pub fn conversation_id(&self) -> String {
        self.account
            .as_ref()
            .and_then(|account| account.person_id().ok())
            .map_or_else(|| self.member_id.clone(), |id| conversation_id(&id))
    }

    /// Whether the block covers the device with this hex member id.
    pub fn covers(&self, member_id: &str) -> bool {
        match self.account {
            Some(_) => self.devices.iter().any(|device| device == member_id),
            None => self.member_id == member_id,
        }
    }
}

/// The member a host key directory last vouched for under an account.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountBinding {
    pub directory: String,
    pub account: String,
    pub member: ContactRef,
}

/// A host key directory mapped an account to a different member id than
/// before. Kept until the host acknowledges its event.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyChange {
    pub event_id: String,
    pub directory: String,
    pub account: String,
    pub previous: ContactRef,
    pub current: ContactRef,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Directory {
    pub name: String,
    pub relays: Vec<String>,
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub blocked: Vec<Blocked>,
    #[serde(default)]
    pub accounts: Vec<AccountBinding>,
    #[serde(default)]
    pub key_changes: Vec<KeyChange>,
    /// Relays this user stopped advertising that may still hold mail.
    #[serde(default)]
    pub dropped: Vec<DroppedRelay>,
    /// Names the newest relay change until the card announcing it went to
    /// every contact. Card update ids derive from it, so finishing an
    /// announcement a crash interrupted sends nothing twice, and moving back
    /// to an earlier card is still a new update.
    #[serde(default)]
    pub pending_move: Option<String>,
    /// Per contact (member id hex), `issued_at_ms` of the newest card update
    /// applied, so an older one that arrives later does not move them back.
    #[serde(default)]
    pub card_updates: std::collections::BTreeMap<String, u64>,
    /// The contact change the core and this directory may not both hold yet.
    #[serde(default)]
    pub contact_step: Option<ContactStep>,
    /// The event that told of the newest decision another of this user's
    /// devices made, so it is followed once.
    #[serde(default)]
    pub last_decision: Option<String>,
    /// People the user added on another device, whose list is not here yet.
    #[serde(default)]
    pub awaited_persons: Vec<Account>,
    /// Where this user's other devices (member id hex) said they read their
    /// mail, newer than what the device list says.
    #[serde(default)]
    pub own_device_relays: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub known_relays: Vec<KnownRelay>,
    /// What the ids of messages the client sent on its own derive from,
    /// newest last, so their delivery receipts are not shown to the host.
    #[serde(default)]
    pub quiet_seeds: Vec<String>,
    /// The newest group texts sent under an id the host chose, oldest first.
    #[serde(default)]
    pub group_sends: Vec<GroupSend>,
    /// The APNs token this user's relays wake.
    #[serde(default)]
    pub push_token: Option<String>,
    /// Tokens taken back that a relay may still hold.
    #[serde(default)]
    pub push_removals: Vec<PushRemoval>,
    /// The state was exported to another device, so this client may not run.
    #[serde(default)]
    pub exported: bool,
    #[cfg(feature = "history")]
    #[serde(default)]
    pub(crate) approvals: crate::client::approval::Approvals,
    #[serde(default)]
    pub(crate) linking: crate::client::Linking,
}

/// A relay this user dropped. It is read until it is empty and every contact
/// has acknowledged the card that left it out, or until the relay would have
/// expired anything left on it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DroppedRelay {
    pub url: String,
    pub dropped_at_ms: i64,
    /// Ids of the card updates whose delivery receipts are still owed.
    pub awaiting: Vec<String>,
    /// The push token it was given while advertised and may still hold.
    #[serde(default)]
    pub push_token: Option<String>,
}

/// A change to a contact in both the core and the directory, kept here until
/// both have it. `id` names it, so finishing it again repeats nothing.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactStep {
    pub id: String,
    pub change: ContactChange,
    /// Another of this user's devices told this one, so they all know.
    #[serde(default)]
    pub from_own_device: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ContactChange {
    /// `card` is the encoded contact card to register in the core.
    Add { contact: Contact, card: Vec<u8> },
    /// `quiet` when adding them accepted their request, so the host never
    /// learns the acceptance's id.
    Accept {
        member_id: String,
        #[serde(default)]
        quiet: bool,
    },
    /// Forgets a contact or a declined requester.
    #[serde(alias = "Decline")]
    Remove {
        member_id: String,
        /// Forgets every device of the account.
        #[serde(default)]
        account: Option<Account>,
        /// It answers a message request.
        #[serde(default)]
        declines: bool,
    },
    /// Turns a contact into a request of this user's.
    Request { member_id: String },
    Block {
        member_id: String,
        name: String,
        #[serde(default)]
        account: Option<Account>,
    },
    Unblock {
        member_id: String,
        #[serde(default)]
        account: Option<Account>,
    },
}

/// A group text sent under an id the host chose, and the message id the core
/// gave it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroupSend {
    pub id: String,
    pub message_id: String,
}

/// A push token `relay` has yet to confirm it forgot.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushRemoval {
    pub token: String,
    pub relay: String,
}

/// A relay this user or one of their groups uses or used, so it already
/// knows this user's network address. Attachments are fetched from these only.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownRelay {
    pub url: String,
    /// When it was last left, or `None` while in use.
    pub left_at_ms: Option<i64>,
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
        Self::decode(&bytes)
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, VaultError> {
        serde_json::from_slice(bytes).map_err(|_| VaultError::Corrupt("contact directory"))
    }

    pub(crate) fn encode(&self) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        serde_json::to_vec(self)
            .map(Zeroizing::new)
            .map_err(|_| VaultError::Corrupt("contact directory"))
    }

    pub fn save(&self, vault: &Vault) -> Result<(), VaultError> {
        vault.store(LABEL, &self.encode()?)
    }

    pub fn find(&self, member: &MemberId) -> Option<&Contact> {
        let key = hex::encode(member.as_bytes());
        self.contact(&key)
    }

    pub fn contact(&self, member_id: &str) -> Option<&Contact> {
        self.contacts
            .iter()
            .find(|contact| contact.member_id == member_id)
    }

    pub fn find_mut(&mut self, member_id: &str) -> Option<&mut Contact> {
        self.contacts
            .iter_mut()
            .find(|contact| contact.member_id == member_id)
    }

    /// Resolves a contact by name (exact, then prefix, case-insensitive) or
    /// by a member id hex prefix of at least six characters. Any device of a
    /// person stands for them all.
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
            [first, rest @ ..]
                if first.account.is_some()
                    && rest.iter().all(|other| other.account == first.account) =>
            {
                Ok(first)
            }
            [] => Err(ClientError::UnknownContact(query.into())),
            _ => Err(ClientError::Ambiguous(query.into())),
        }
    }
}
