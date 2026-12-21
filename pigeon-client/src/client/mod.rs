// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client: `pigeon-core` plus the contact directory, relay delivery, and
//! the event stream a host reads (see [`crate::event`]).
//!
//! Every effect follows the same crash-safe order the iOS `SessionManager`
//! uses: core commits a transaction (sealed checkpoint), the host records what
//! it learned and acknowledges it, and only then are the core's events
//! acknowledged and the relay's copy deleted. A crash between steps replays an
//! idempotent command instead of losing a message or reusing a ratchet index.

mod attachments;
mod changes;
mod contacts;
mod events;
mod group;
mod group_reaction;
mod group_relay;
mod invite;
mod model;
mod receive;
mod relays;
mod send;
#[cfg(test)]
pub(crate) mod tests;
mod trust;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pigeon_core::{
    wire_proto as proto, ClientCommand, MemberId, PigeonClient, Signature, SigningPublicKey,
};
use prost::Message;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub use crate::route::Disposition;
pub use group::Group;
pub use invite::{Invite, InviteJoin, InviteMode, InviteProgress, JoinRequest};
pub use model::{ClientError, Deposit, GroupError, InviteError, Received};
pub use receive::SpoolApplied;
pub use trust::Attestation;

use crate::card::{self, VerifiedCard};
use crate::directory::{Contact, Directory, Relationship, TrustLevel};
use crate::identity::{CliIdentity, SealedCheckpointStore};
use crate::vault::Vault;

pub struct Client {
    vault: Arc<Vault>,
    identity: CliIdentity,
    core: PigeonClient<SealedCheckpointStore, CliIdentity>,
    directory: Directory,
    /// Outbound items a relay has stored, oldest first, each waiting for
    /// the host to acknowledge its `Sent` event before the core forgets it.
    stored: Vec<events::Stored>,
    /// Event ids acknowledged in this session, so a repeated `ack` is a no-op.
    acked: HashSet<String>,
}

impl Client {
    /// Creates a new identity in an empty vault.
    /// Creates a new identity in an empty vault. The vault is shared with
    /// the host, which may seal its own state under labels of its own.
    pub fn create(vault: Arc<Vault>, name: &str, relays: Vec<String>) -> Result<Self, ClientError> {
        let identity = CliIdentity::create(&vault)?;
        let directory = Directory {
            name: card::sanitize_name(name),
            relays,
            ..Directory::default()
        };
        let client = Self::assemble(vault, identity, directory)?;
        client.save()?;
        Ok(client)
    }

    /// Opens an existing identity. Events the host had not acknowledged
    /// before the last run ended are returned by `next_event` again.
    pub fn open(vault: Arc<Vault>) -> Result<Self, ClientError> {
        let identity = CliIdentity::load(&vault)?;
        let directory = Directory::load(&vault)?;
        let mut client = Self::assemble(vault, identity, directory)?;
        client.announce_move()?;
        Ok(client)
    }

    fn assemble(
        vault: Arc<Vault>,
        identity: CliIdentity,
        directory: Directory,
    ) -> Result<Self, ClientError> {
        let core = PigeonClient::new(SealedCheckpointStore::new(vault.clone()), identity.clone())?;
        Ok(Self {
            vault,
            identity,
            core,
            directory,
            stored: Vec::new(),
            acked: HashSet::new(),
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

    /// The 32-byte ML-DSA-65 root seed, for a platform key store that lets a
    /// process without the vault drain the mailbox
    /// ([`relay::drain_to_spool`](crate::relay::drain_to_spool)). Whoever
    /// holds it can empty the mailbox and sign as this identity.
    pub fn root_seed(&self) -> Result<Zeroizing<[u8; 32]>, ClientError> {
        Ok(self.identity.root_seed()?)
    }

    pub fn name(&self) -> &str {
        &self.directory.name
    }

    pub fn relays(&self) -> &[String] {
        &self.directory.relays
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.directory.contacts
    }

    pub fn card(&self) -> Result<Vec<u8>, ClientError> {
        Ok(self
            .core
            .contact_card(self.directory.name.as_str(), self.directory.relays.clone())?)
    }

    pub fn safety_number(&self, contact: &Contact) -> Result<String, ClientError> {
        Ok(pigeon_core::safety_number(
            &self.member_id(),
            &contact.member()?,
        ))
    }

    /// Adds a contact from a card. `mutual` means both sides added each other
    /// in person (QR swap), can message freely, and are verified in person;
    /// otherwise this is an unverified message request the other side must
    /// accept. Adding a known contact's card refreshes its relays only.
    pub fn add_contact(&mut self, input: &str, mutual: bool) -> Result<Contact, ClientError> {
        let verified = card::verify(&card::decode_input(input)?)?;
        if verified.member_id == self.member_id() {
            return Err(ClientError::NotAllowed("that is your own card"));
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
        // The core unblocks a member whose card is added; so does the list.
        self.directory
            .blocked
            .retain(|blocked| blocked.member_id != hex::encode(verified.member_id.as_bytes()));
        let contact = Contact {
            member_id: hex::encode(verified.member_id.as_bytes()),
            name: verified.name,
            relays: verified.relay_urls,
            relationship,
            trust: if mutual {
                TrustLevel::VerifiedInPerson
            } else {
                TrustLevel::Unverified
            },
        };
        self.directory.contacts.push(contact.clone());
        self.save()?;
        Ok(contact)
    }

    /// A contact's newer card moves where we deliver to them. Name, trust,
    /// and relationship stay as they are.
    fn refresh_relays(
        &mut self,
        existing: Contact,
        card: &VerifiedCard,
    ) -> Result<Contact, ClientError> {
        if existing.relays == card.relay_urls {
            return Ok(existing);
        }
        self.register_in_core(card, existing.relationship)?;
        let refreshed = Contact {
            relays: card.relay_urls.clone(),
            ..existing
        };
        if let Some(stored) = self.directory.find_mut(&refreshed.member_id) {
            *stored = refreshed.clone();
        }
        self.save()?;
        Ok(refreshed)
    }

    fn register_in_core(
        &mut self,
        card: &VerifiedCard,
        relationship: Relationship,
    ) -> Result<(), ClientError> {
        let relay_url = card.relay_urls.first().cloned().unwrap_or_default();
        // A fresh id each time: after a block or decline the same card must
        // register again and send a fresh KeyPackage, not replay the first.
        self.execute_proto(
            format!("register-pairwise-contact:{}", new_uuid()),
            proto::client_command::Body::RegisterPairwiseContact(proto::RegisterPairwiseContact {
                contact_card: card.encoded.clone(),
                relay_url,
                relationship: match relationship {
                    Relationship::Contact => proto::PairwiseRelationship::Contact,
                    Relationship::OutgoingRequest => proto::PairwiseRelationship::OutgoingRequest,
                    Relationship::IncomingRequest => proto::PairwiseRelationship::IncomingRequest,
                } as i32,
                own_relay_urls: self.directory.relays.clone(),
            }),
        )
    }

    /// Resolves a contact by name prefix (case-insensitive) or member id hex prefix.
    pub fn resolve(&self, query: &str) -> Result<Contact, ClientError> {
        self.directory.resolve(query).cloned()
    }

    /// Records that the user compared the safety number with this contact,
    /// the only way a vouched or unverified contact becomes verified in person.
    pub fn mark_verified(&mut self, member_id: &str) -> Result<(), ClientError> {
        if let Some(contact) = self.directory.find_mut(member_id) {
            contact.trust = TrustLevel::VerifiedInPerson;
        }
        self.save()
    }

    pub fn rename(&mut self, member_id: &str, name: &str) -> Result<(), ClientError> {
        if let Some(contact) = self.directory.find_mut(member_id) {
            contact.name = card::sanitize_name(name);
        }
        self.save()
    }

    fn snapshot(&self) -> Result<proto::ClientSnapshot, ClientError> {
        Ok(self.core.snapshot()?.into_proto())
    }

    fn execute(&mut self, command: ClientCommand) -> Result<(), ClientError> {
        self.core.execute(command)?;
        Ok(())
    }

    fn execute_proto(
        &mut self,
        command_id: String,
        body: proto::client_command::Body,
    ) -> Result<(), ClientError> {
        let command = proto::ClientCommand {
            version: pigeon_core::PROTOCOL_VERSION,
            command_id,
            body: Some(body),
        };
        self.execute(ClientCommand::decode(&command.encode_to_vec())?)
    }

    fn find_by_member(&self, member: &MemberId) -> Option<&Contact> {
        self.directory.find(member)
    }

    fn save(&self) -> Result<(), ClientError> {
        Ok(self.directory.save(&self.vault)?)
    }
}

pub fn validate_relays(relays: &[String]) -> Result<(), ClientError> {
    if relays.iter().all(|url| card::is_valid_relay_url(url)) {
        Ok(())
    } else {
        Err(ClientError::NotAllowed(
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
    uuid_from(bytes)
}

/// A v4-shaped UUID derived from `seed`, for ids that must be the same every
/// time the same work is retried.
fn derived_uuid(seed: &[u8]) -> String {
    let digest = Sha256::digest(seed);
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid_from(bytes)
}

fn uuid_from(mut bytes: [u8; 16]) -> String {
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
