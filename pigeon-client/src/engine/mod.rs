// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The terminal client's messaging engine: `pigeon-core` plus the host-owned
//! state the app keeps beside it (contact names, relays, history).
//!
//! Every effect follows the same crash-safe order the iOS `SessionManager`
//! uses: core commits a transaction (sealed checkpoint), the host records what
//! it learned and seals its own state, and only then are the core's events
//! acknowledged and the relay's copy deleted. A crash between steps replays an
//! idempotent command instead of losing a message or reusing a ratchet index.

mod model;
mod receive;
mod send;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pigeon_core::{
    wire_proto as proto, ClientCommand, Error as CoreError, MemberId, PigeonClient, Signature,
    SigningPublicKey,
};
use prost::Message;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use crate::route::Disposition;
pub use model::{Contact, Delivery, Deposit, EngineError, HistoryEntry, Notice, Relationship};

use crate::card::{self, VerifiedCard};
use crate::identity::{CliIdentity, SealedCheckpointStore};
use crate::vault::{Vault, VaultError};

const APP_LABEL: &str = "app";
const MAX_HISTORY_PER_CONTACT: usize = 2_000;

#[derive(Default, Serialize, Deserialize)]
struct AppState {
    name: String,
    relays: Vec<String>,
    contacts: Vec<Contact>,
    history: BTreeMap<String, Vec<HistoryEntry>>,
}

pub struct Engine {
    vault: Arc<Vault>,
    identity: CliIdentity,
    client: PigeonClient<SealedCheckpointStore, CliIdentity>,
    app: AppState,
}

impl Engine {
    /// Creates a new identity in an empty vault.
    pub fn create(vault: Vault, name: &str, relays: Vec<String>) -> Result<Self, EngineError> {
        let vault = Arc::new(vault);
        let identity = CliIdentity::create(&vault)?;
        let app = AppState {
            name: card::sanitize_name(name),
            relays,
            ..AppState::default()
        };
        let mut engine = Self::assemble(vault, identity, app)?;
        engine.save()?;
        Ok(engine)
    }

    pub fn open(vault: Vault) -> Result<Self, EngineError> {
        let vault = Arc::new(vault);
        let identity = CliIdentity::load(&vault)?;
        let app = match vault.load(APP_LABEL)? {
            Some(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| VaultError::Corrupt("app state"))?
            }
            None => AppState::default(),
        };
        let mut engine = Self::assemble(vault, identity, app)?;
        // Events committed before a crash are re-absorbed (idempotently).
        engine.absorb_pending_events()?;
        Ok(engine)
    }

    fn assemble(
        vault: Arc<Vault>,
        identity: CliIdentity,
        app: AppState,
    ) -> Result<Self, EngineError> {
        let client =
            PigeonClient::new(SealedCheckpointStore::new(vault.clone()), identity.clone())?;
        Ok(Self {
            vault,
            identity,
            client,
            app,
        })
    }

    // MARK: - Identity and contacts

    pub fn public_identity(&self) -> SigningPublicKey {
        self.identity.public()
    }

    pub fn member_id(&self) -> MemberId {
        MemberId::of(&self.public_identity())
    }

    pub fn mailbox_address(&self) -> [u8; 32] {
        pigeon_core::mailbox_address(&self.public_identity())
    }

    /// Answers a relay mailbox challenge with the root identity key.
    pub fn sign_relay_challenge(&self, nonce: &[u8; 32]) -> Signature {
        self.identity.sign_mailbox_challenge(nonce)
    }

    pub fn name(&self) -> &str {
        &self.app.name
    }

    pub fn relays(&self) -> &[String] {
        &self.app.relays
    }

    pub fn set_relays(&mut self, relays: Vec<String>) -> Result<(), EngineError> {
        validate_relays(&relays)?;
        self.app.relays = relays;
        self.save()
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.app.contacts
    }

    pub fn card(&self) -> Result<Vec<u8>, EngineError> {
        Ok(self
            .client
            .contact_card(self.app.name.as_str(), self.app.relays.clone())?)
    }

    pub fn safety_number(&self, contact: &Contact) -> Result<String, EngineError> {
        Ok(pigeon_core::safety_number(
            &self.member_id(),
            &contact.member()?,
        ))
    }

    /// Adds a contact from a card. `mutual` means both sides added each other
    /// in person (QR swap) and can message freely; otherwise this is a
    /// message request the other side must accept.
    pub fn add_contact(&mut self, input: &str, mutual: bool) -> Result<Contact, EngineError> {
        let verified = card::verify(&card::decode_input(input)?)?;
        if verified.member_id == self.member_id() {
            return Err(EngineError::NotAllowed("that is your own card"));
        }
        if let Some(existing) = self.find_by_member(&verified.member_id).cloned() {
            return self.refresh_relays(existing, &verified);
        }
        let relationship = if mutual {
            Relationship::Contact
        } else {
            Relationship::OutgoingRequest
        };
        self.register_in_core(&verified, relationship)?;
        let contact = Contact {
            member_id: hex::encode(verified.member_id.as_bytes()),
            name: verified.name,
            relays: verified.relay_urls,
            relationship,
            verified: mutual,
        };
        self.app.contacts.push(contact.clone());
        self.save()?;
        Ok(contact)
    }

    /// A contact's newer card moves where we deliver to them. Name, trust,
    /// and relationship stay as they are.
    fn refresh_relays(
        &mut self,
        existing: Contact,
        card: &VerifiedCard,
    ) -> Result<Contact, EngineError> {
        if existing.relays == card.relay_urls {
            return Ok(existing);
        }
        self.register_in_core(card, existing.relationship)?;
        let refreshed = Contact {
            relays: card.relay_urls.clone(),
            ..existing
        };
        if let Some(stored) = self.contact_mut(&refreshed.member_id) {
            *stored = refreshed.clone();
        }
        self.save()?;
        Ok(refreshed)
    }

    fn register_in_core(
        &mut self,
        card: &VerifiedCard,
        relationship: Relationship,
    ) -> Result<(), EngineError> {
        let relay_url = card.relay_urls.first().cloned().unwrap_or_default();
        let digest = Sha256::new()
            .chain_update(&card.encoded)
            .chain_update(relay_url.as_bytes())
            .finalize();
        self.execute(ClientCommand::register_pairwise_contact_with_relationship(
            format!("register-pairwise-contact:{}", hex::encode(digest)),
            card.encoded.clone(),
            relay_url,
            match relationship {
                Relationship::Contact => proto::PairwiseRelationship::Contact,
                Relationship::OutgoingRequest => proto::PairwiseRelationship::OutgoingRequest,
                Relationship::IncomingRequest => proto::PairwiseRelationship::IncomingRequest,
            },
        )?)
    }

    /// Resolves a contact by name prefix (case-insensitive) or member id hex prefix.
    pub fn resolve(&self, query: &str) -> Result<Contact, EngineError> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Err(EngineError::UnknownContact(query.into()));
        }
        let exact: Vec<_> = self
            .app
            .contacts
            .iter()
            .filter(|contact| contact.name.to_lowercase() == needle)
            .collect();
        let candidates: Vec<_> = if exact.is_empty() {
            self.app
                .contacts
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
            [one] => Ok((*one).clone()),
            [] => Err(EngineError::UnknownContact(query.into())),
            _ => Err(EngineError::Ambiguous(query.into())),
        }
    }

    pub fn mark_verified(&mut self, member_id: &str) -> Result<(), EngineError> {
        if let Some(contact) = self.contact_mut(member_id) {
            contact.verified = true;
        }
        self.save()
    }

    pub fn rename(&mut self, member_id: &str, name: &str) -> Result<(), EngineError> {
        if let Some(contact) = self.contact_mut(member_id) {
            contact.name = card::sanitize_name(name);
        }
        self.save()
    }

    pub fn history(&self, member_id: &str) -> &[HistoryEntry] {
        self.app.history.get(member_id).map_or(&[], Vec::as_slice)
    }

    fn snapshot(&self) -> Result<proto::ClientSnapshot, EngineError> {
        let encoded = self.client.snapshot()?.encode();
        proto::ClientSnapshot::decode(encoded.as_slice())
            .map_err(|_| EngineError::Core(CoreError::Serialization))
    }

    fn execute(&mut self, command: ClientCommand) -> Result<(), EngineError> {
        self.client.execute(command)?;
        Ok(())
    }

    fn execute_proto(
        &mut self,
        command_id: String,
        body: proto::client_command::Body,
    ) -> Result<(), EngineError> {
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id,
            body: Some(body),
        };
        self.execute(ClientCommand::decode(&command.encode_to_vec())?)
    }

    fn find_by_member(&self, member: &MemberId) -> Option<&Contact> {
        let key = hex::encode(member.as_bytes());
        self.app
            .contacts
            .iter()
            .find(|contact| contact.member_id == key)
    }

    fn contact_mut(&mut self, member_id: &str) -> Option<&mut Contact> {
        self.app
            .contacts
            .iter_mut()
            .find(|contact| contact.member_id == member_id)
    }

    fn push_history(&mut self, member_id: &str, entry: HistoryEntry) {
        let history = self.app.history.entry(member_id.to_owned()).or_default();
        history.push(entry);
        if history.len() > MAX_HISTORY_PER_CONTACT {
            let excess = history.len() - MAX_HISTORY_PER_CONTACT;
            history.drain(..excess);
        }
    }

    fn push_system(&mut self, member_id: &str, id: &str, text: &str) {
        if self.history(member_id).iter().any(|entry| entry.id == id) {
            return;
        }
        self.push_history(
            member_id,
            HistoryEntry::system(id.to_owned(), false, text.to_owned()),
        );
    }

    fn record(&mut self, member_id: &str, entry: HistoryEntry) -> Result<(), EngineError> {
        self.push_history(member_id, entry);
        self.save()
    }

    fn save(&mut self) -> Result<(), EngineError> {
        let bytes = zeroize::Zeroizing::new(
            serde_json::to_vec(&self.app).map_err(|_| VaultError::Corrupt("app state"))?,
        );
        self.vault.store(APP_LABEL, &bytes)?;
        Ok(())
    }
}

pub fn validate_relays(relays: &[String]) -> Result<(), EngineError> {
    if relays.iter().all(|url| card::is_valid_relay_url(url)) {
        Ok(())
    } else {
        Err(EngineError::NotAllowed(
            "relay URLs must start with ws:// or wss://",
        ))
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// A random RFC 4122 v4 UUID, so application ids match the app's format.
pub fn new_uuid() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("OS entropy source failed");
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode_upper(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}
