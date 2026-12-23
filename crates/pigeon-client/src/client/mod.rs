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

#[cfg(feature = "history")]
pub(crate) mod approval;
mod attachments;
mod changes;
mod contact_steps;
mod contacts;
mod content;
mod decisions;
mod events;
mod group;
mod group_devices;
mod group_members;
mod group_move;
mod group_receipts;
mod group_relay;
mod group_sends;
#[cfg(feature = "history")]
mod history;
#[cfg(not(feature = "history"))]
#[path = "history_off.rs"]
mod history;
#[cfg(feature = "history")]
mod history_contacts;
mod ids;
pub mod import;
mod interrupted;
mod invite;
mod known_relays;
mod model;
#[cfg(feature = "history")]
mod observed;
mod person_events;
mod persons;
mod push;
mod quiet;
mod receive;
mod recipient;
mod relays;
mod resend;
mod send;
mod state_export;
#[cfg(test)]
pub(crate) mod tests;
mod trust;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Instant;

use pigeon_core::{
    AccountName, ClientCommand, ClientOutput, MemberId, PigeonClient, Signature, SigningPublicKey,
    wire_proto as proto,
};
use prost::Message;
use zeroize::Zeroizing;

pub use crate::route::Disposition;
#[cfg(feature = "history")]
pub use approval::{ApprovalStatus, DeviceApproval, HistoryCode};
pub use contacts::Chat;
pub use content::Draft;
pub use group::Group;
pub use group_devices::{GroupPerson, HeldChange};
pub(crate) use group_relay::NextCandidate;
#[cfg(feature = "history")]
pub use history::{
    LendClient, fetch_history_attachment, restart_history_store, rotate_history_key, sync_history,
};
use ids::derived_uuid;
pub use ids::{new_uuid, now_ms};
pub use invite::{Invite, InviteJoin, InviteMode, InviteProgress, JoinRequest};
pub use model::{ClientError, Deposit, GroupError, InviteError, Received};
pub use receive::SpoolApplied;
pub use recipient::Recipient;
pub use trust::Attestation;

use crate::card::{self, VerifiedCard};
use crate::directory::{Contact, ContactChange, Directory, Relationship, TrustLevel};
use crate::identity::{
    ClientIdentity, HostIdentity, HostKeys, SealedCheckpointStore, SealedIdentity,
};
use crate::vault::{Contents, Vault, VaultError};

pub struct Client {
    vault: Arc<Vault>,
    identity: ClientIdentity,
    core: PigeonClient<SealedCheckpointStore, ClientIdentity>,
    directory: Directory,
    outbox: events::Outbox,
    /// Accounts whose device list the host is asked for, by event id.
    lists_wanted: Vec<(String, AccountName)>,
    /// Event ids acknowledged in this session. A peer can make the core raise
    /// one again, and `next_event` settles it without handing it over twice.
    acked: HashSet<String>,
    /// Whether an envelope was left on its relay because a key was unreadable.
    refused_for_keys: bool,
    /// When each group's queued delivery receipts are sent, by group id.
    receipts_due: BTreeMap<Vec<u8>, Instant>,
    /// Whether a locked key kept receipts from being sent.
    receipts_need_keys: bool,
    /// The persons whose devices in a group differ from their list, by group
    /// and person id.
    group_syncs: BTreeMap<(Vec<u8>, Vec<u8>), group_devices::Sync>,
    /// Groups found waiting at a change that cannot be checked, by coordination
    /// id. Their entries are not read again until the host decides.
    held_groups: BTreeSet<Vec<u8>>,
    #[cfg(feature = "history")]
    history: Option<history::Kept>,
}

impl Client {
    /// Creates a new identity in an empty vault. The vault is shared with
    /// the host, which may seal its own state under labels of its own. The
    /// identity is written last, so a crash before that leaves a vault that
    /// [`Vault::create`] replaces.
    pub fn create(vault: Arc<Vault>, name: &str, relays: Vec<String>) -> Result<Self, ClientError> {
        Self::create_new(vault, name, relays, |vault| {
            SealedIdentity::create(vault).map(ClientIdentity::Sealed)
        })
    }

    /// Creates a client whose identity keys stay in the host's key store. The
    /// host has made its root key already, and `keys` makes the others on
    /// first use. The vault opens only with the same keys from then on.
    pub fn create_with_host_keys(
        vault: Arc<Vault>,
        keys: HostKeys,
        name: &str,
        relays: Vec<String>,
    ) -> Result<Self, ClientError> {
        Self::create_new(vault, name, relays, |vault| {
            let identity = HostIdentity::read(keys)?;
            identity.bind(vault)?;
            Ok(ClientIdentity::Host(Arc::new(identity)))
        })
    }

    fn create_new(
        vault: Arc<Vault>,
        name: &str,
        relays: Vec<String>,
        make_identity: impl FnOnce(&Arc<Vault>) -> Result<ClientIdentity, VaultError>,
    ) -> Result<Self, ClientError> {
        validate_relays(&relays)?;
        let directory = Directory {
            name: card::sanitize_name(name),
            relays,
            ..Directory::default()
        };
        match vault.contents()? {
            Contents::Unused => {}
            Contents::Importing => return Err(VaultError::ImportUnfinished.into()),
            Contents::InUse => return Err(VaultError::AlreadyExists.into()),
        }
        directory.save(&vault)?;
        let identity = make_identity(&vault)?;
        Self::assemble(vault, identity, directory)
    }

    /// Opens an existing identity. Events the host had not acknowledged
    /// before the last run ended are returned by `next_event` again.
    pub fn open(vault: Arc<Vault>) -> Result<Self, ClientError> {
        if vault.contents()? == Contents::Unused {
            return Err(VaultError::NotInitialized.into());
        }
        let identity = ClientIdentity::Sealed(SealedIdentity::load(&vault)?);
        Self::resume(vault, identity)
    }

    /// Opens a client made by [`Client::create_with_host_keys`] or an import.
    /// Fails if `keys` holds another identity. The root key must be readable;
    /// a key that is not readable yet delays only what needs it (see
    /// [`Client::keys_available`]).
    pub fn open_with_host_keys(vault: Arc<Vault>, keys: HostKeys) -> Result<Self, ClientError> {
        if vault.contents()? == Contents::Unused {
            return Err(VaultError::NotInitialized.into());
        }
        let identity = ClientIdentity::Host(Arc::new(HostIdentity::load(&vault, keys)?));
        Self::resume(vault, identity)
    }

    fn resume(vault: Arc<Vault>, identity: ClientIdentity) -> Result<Self, ClientError> {
        let directory = Directory::load(&vault)?;
        let mut client = Self::assemble(vault, identity, directory)?;
        if !client.is_exported() {
            client.settle_after_open()?;
        }
        Ok(client)
    }

    /// Finishes what an earlier run left part way, and drops what expired.
    fn settle_after_open(&mut self) -> Result<(), ClientError> {
        self.reconcile_contacts()?;
        self.note_relays()?;
        self.note_group_sends()?;
        self.expire_invites()?;
        self.keys_available().map(drop)
    }

    fn assemble(
        vault: Arc<Vault>,
        identity: ClientIdentity,
        directory: Directory,
    ) -> Result<Self, ClientError> {
        let core = PigeonClient::new(SealedCheckpointStore::new(vault.clone()), identity.clone())?;
        let mut client = Self {
            vault,
            identity,
            core,
            directory,
            outbox: events::Outbox::default(),
            lists_wanted: Vec::new(),
            acked: HashSet::new(),
            refused_for_keys: false,
            receipts_due: BTreeMap::new(),
            receipts_need_keys: false,
            group_syncs: BTreeMap::new(),
            held_groups: BTreeSet::new(),
            #[cfg(feature = "history")]
            history: None,
        };
        client.schedule_kept_group_receipts()?;
        Ok(client)
    }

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
    pub fn sign_relay_challenge(&self, nonce: &[u8; 32]) -> Result<Signature, ClientError> {
        self.identity
            .sign_mailbox_challenge(nonce)
            .map_err(|error| ClientError::Core(error.into()))
    }

    /// The 32-byte ML-DSA-65 root seed, for a platform key store that lets a
    /// process without the vault drain the mailbox
    /// ([`relay::drain_to_spool`](crate::relay::drain_to_spool)). Whoever
    /// holds it can empty the mailbox and sign as this identity. Refused when
    /// the host's own key store holds the root key.
    pub fn root_seed(&self) -> Result<Zeroizing<[u8; 32]>, ClientError> {
        self.identity.root_seed()?.ok_or(ClientError::NotAllowed(
            "the root key is in the host's own key store; read it there",
        ))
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
            .contact_card(self.directory.name.as_str(), self.advertised_relays())?)
    }

    /// The relays contacts are told about: the first ones a card has room for.
    /// The rest are still read.
    fn advertised_relays(&self) -> Vec<String> {
        let relays = self.directory.relays.iter();
        relays.take(card::MAX_ADVERTISED_RELAYS).cloned().collect()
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
        self.refuse_blocked_person(&verified.member_id)?;
        if let Some(existing) = self.find_by_member(&verified.member_id).cloned() {
            return self.refresh_relays(existing, &verified);
        }
        let relationship = if mutual {
            Relationship::Contact
        } else {
            Relationship::OutgoingRequest
        };
        let trust = if mutual {
            TrustLevel::VerifiedInPerson
        } else {
            TrustLevel::Unverified
        };
        self.add(verified, relationship, trust)
    }

    /// Adds a new contact. When their KeyPackage arrived first, the core
    /// holds them as a waiting request. Both sides then chose each other, so
    /// adding them accepts it, as the app does, also when `relationship` asks
    /// for a request of this user's own.
    fn add(
        &mut self,
        card: VerifiedCard,
        relationship: Relationship,
        trust: TrustLevel,
    ) -> Result<Contact, ClientError> {
        let member = card.member_id;
        let contact = Contact {
            member_id: hex::encode(member.as_bytes()),
            name: card.name,
            relays: card.relay_urls,
            relationship,
            trust,
            preferred_relay: None,
            account: None,
        };
        self.change_contact(ContactChange::Add {
            contact: contact.clone(),
            card: card.encoded,
        })?;
        let added = self.find_by_member(&member).cloned().unwrap_or(contact);
        if added.relationship == Relationship::IncomingRequest {
            self.accept_quietly(&added)?;
            return Ok(Contact {
                relationship: Relationship::Contact,
                ..added
            });
        }
        Ok(added)
    }

    /// A contact's newer card moves where we deliver to them. Name, trust,
    /// and relationship stay as they are.
    fn refresh_relays(
        &mut self,
        existing: Contact,
        card: &VerifiedCard,
    ) -> Result<Contact, ClientError> {
        let registered = self.core_relationship(&card.member_id)?.is_some();
        if registered && existing.relays == card.relay_urls {
            return Ok(existing);
        }
        let refreshed = Contact {
            relays: card.relay_urls.clone(),
            preferred_relay: existing
                .preferred_relay
                .filter(|preferred| card.relay_urls.contains(preferred)),
            ..existing
        };
        self.register_in_core(&new_uuid(), card, refreshed.relationship)?;
        if let Some(stored) = self.directory.find_mut(&refreshed.member_id) {
            *stored = refreshed.clone();
        }
        self.save()?;
        Ok(refreshed)
    }

    /// `id` is fresh for each registration: after a block or decline the
    /// same card must register again and send a fresh KeyPackage, not replay
    /// the first.
    fn register_in_core(
        &mut self,
        id: &str,
        card: &VerifiedCard,
        relationship: Relationship,
    ) -> Result<(), ClientError> {
        let relay_url = card.relay_urls.first().cloned().unwrap_or_default();
        self.execute_proto(
            format!("register-pairwise-contact:{id}"),
            proto::client_command::Body::RegisterPairwiseContact(proto::RegisterPairwiseContact {
                contact_card: card.encoded.clone(),
                relay_url,
                relationship: match relationship {
                    Relationship::Contact => proto::PairwiseRelationship::Contact,
                    Relationship::OutgoingRequest => proto::PairwiseRelationship::OutgoingRequest,
                    Relationship::IncomingRequest => proto::PairwiseRelationship::IncomingRequest,
                } as i32,
                own_relay_urls: self.advertised_relays(),
            }),
        )
    }

    /// Changes this user's own display name. Cards made from now on carry it;
    /// contacts who have an earlier card keep the name they gave this user.
    pub fn set_name(&mut self, name: &str) -> Result<(), ClientError> {
        self.directory.name = card::sanitize_name(name);
        self.save()
    }

    /// Resolves a contact by name prefix (case-insensitive) or member id hex prefix.
    pub fn resolve(&self, query: &str) -> Result<Contact, ClientError> {
        self.directory.resolve(query).cloned()
    }

    /// Records that the user compared the safety number with this contact,
    /// the only way a vouched or unverified contact becomes verified in person.
    pub fn mark_verified(&mut self, member_id: &str) -> Result<(), ClientError> {
        self.listed(member_id)?.trust = TrustLevel::VerifiedInPerson;
        self.save()
    }

    /// Renames the contact, and every device of theirs that is one.
    pub fn rename(&mut self, member_id: &str, name: &str) -> Result<(), ClientError> {
        let renamed = self.listed(member_id)?.clone();
        for contact in &mut self.directory.contacts {
            let is_theirs = contact.account.is_some() && contact.account == renamed.account;
            if contact.member_id == member_id || is_theirs {
                contact.name = card::sanitize_name(name);
            }
        }
        self.save()
    }

    fn listed(&mut self, member_id: &str) -> Result<&mut Contact, ClientError> {
        self.directory
            .find_mut(member_id)
            .ok_or_else(|| ClientError::UnknownContact(member_id.to_owned()))
    }

    fn snapshot(&self) -> Result<proto::ClientSnapshot, ClientError> {
        Ok(self.core.snapshot()?.into_proto())
    }

    fn execute(&mut self, command: ClientCommand) -> Result<(), ClientError> {
        self.run(command).map(drop)
    }

    /// The one way a command reaches the core.
    fn run(&mut self, command: ClientCommand) -> Result<ClientOutput, ClientError> {
        self.require_not_exported()?;
        self.drop_stale_approvals()?;
        let output = self.core.execute(command)?;
        self.drop_stale_approvals_or_later();
        Ok(output)
    }

    /// A failure must not hide the output of a command that is done. The check
    /// before the next command, or after a restart, drops what this one could not.
    fn drop_stale_approvals_or_later(&mut self) {
        let _ = self.drop_stale_approvals();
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
        self.require_not_exported()?;
        Ok(self.directory.save(&self.vault)?)
    }
}

pub fn validate_relays(relays: &[String]) -> Result<(), ClientError> {
    match relays.iter().find(|url| !card::is_valid_relay_url(url)) {
        None => Ok(()),
        Some(url) => Err(ClientError::InvalidRelayUrl(url.clone())),
    }
}
