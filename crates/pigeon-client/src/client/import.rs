// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking over the state of an app that ran `pigeon-core` itself.
//!
//! MLS state must never run twice: two copies would encrypt different
//! messages under the same keys. So the import ends by replacing the app's
//! checkpoint with a retired one that no core opens, using the
//! app store's own compare-and-swap. That single write decides everything:
//!
//! - Before it, the app's state is whole and the vault is only staged. No
//!   ciphertext made from the staged copy has left this device, and the next
//!   attempt discards it.
//! - After it, the old code cannot load the state, and a copy it still has
//!   in memory cannot save, so it can release nothing. The staged vault is
//!   complete, and running the import again only has to open it.

use std::path::Path;
use std::sync::Arc;

use pigeon_core::{
    ClientCommand, Error as CoreError, MemberId, SealedCheckpoint, StorageError, WholeStateStore,
    wire_proto as proto,
};
use prost::Message;
use sha2::{Digest, Sha256};

use super::{Client, ClientError, Contact, Relationship, TrustLevel, validate_relays};
use crate::card;
use crate::directory::{Blocked, ContactChange, Directory, DroppedRelay, KnownRelay};
use crate::identity::{ClientIdentity, HostIdentity, HostKeys, SealedCheckpointStore};
use crate::vault::{KEY_LEN, Secret, Vault, VaultError};

/// A checkpoint version no core will ever write, so every build refuses a
/// retired checkpoint as an unsupported version instead of starting over.
const RETIRED_VERSION: u32 = u32::MAX;
const IMPORT_ID_LEN: usize = 16;

/// What an app keeps beside its core checkpoint and its keys. Its message
/// history is not here: it stays with the app (ADR 0006).
#[derive(Clone, Debug, Default)]
pub struct ImportedState {
    pub name: String,
    /// Every relay the user reads, in order; contacts are told the first
    /// [`card::MAX_ADVERTISED_RELAYS`].
    pub relays: Vec<String>,
    /// Relays the user stopped advertising and still reads.
    pub dropped_relays: Vec<DroppedRelay>,
    /// Relays no longer read that may still hold attachments for the user.
    pub former_relays: Vec<KnownRelay>,
    /// Whether contacts have yet to be told about the latest relay change.
    pub announce_relays: bool,
    pub contacts: Vec<ImportedContact>,
    pub blocked: Vec<Blocked>,
}

#[derive(Clone, Debug)]
pub struct ImportedContact {
    /// The contact's encoded card.
    pub card: Vec<u8>,
    /// What this user calls them.
    pub name: String,
    pub relays: Vec<String>,
    /// The one of `relays` the user chose to deliver to first.
    pub preferred_relay: Option<String>,
    /// Used only for a contact the checkpoint does not hold; otherwise the
    /// core's own record decides.
    pub relationship: Relationship,
    pub verified_in_person: bool,
    /// `issued_at_ms` of the newest card update applied, or 0.
    pub card_issued_at_ms: u64,
}

/// An import that was refused or did not finish.
#[derive(Debug)]
pub enum ImportError {
    /// The app's store holds no checkpoint.
    NothingToImport,
    /// The app's checkpoint was already imported, into another directory or
    /// into a vault erased since.
    AlreadyImported,
    /// The app's store could not be read, or changed while it was imported.
    /// It is as the app left it, unless the error is a write whose outcome
    /// the store cannot tell yet; then importing again finds out.
    Store(StorageError),
    Client(ClientError),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NothingToImport => f.write_str("there is no app state to import"),
            Self::AlreadyImported => f.write_str(
                "this app state was already imported into another vault and cannot be used again",
            ),
            Self::Store(error) => write!(f, "the app's own store failed: {error}"),
            Self::Client(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl<E: Into<ClientError>> From<E> for ImportError {
    fn from(error: E) -> Self {
        Self::Client(error.into())
    }
}

impl Client {
    /// Moves an app's identity, chats, and contacts into a new vault in `dir`
    /// and returns the client that owns them from now on. `keys` is the key
    /// store the app used and `old` its checkpoint store. The app must have
    /// stopped its own core client.
    ///
    /// It completes or leaves `old` as it was. An error after `old` was
    /// retired, or a crash at any point, is settled by calling it again with
    /// the same arguments. It refuses a directory that already holds a vault.
    /// A host that gives up on a failed import erases `dir` before it uses it
    /// for anything else.
    pub fn import(
        dir: &Path,
        vault_key: &[u8; KEY_LEN],
        keys: HostKeys,
        old: &mut dyn WholeStateStore,
        state: ImportedState,
    ) -> Result<Self, ImportError> {
        if Vault::exists(dir) {
            return Err(VaultError::AlreadyExists.into());
        }
        let checkpoint = old
            .load()
            .map_err(ImportError::Store)?
            .ok_or(ImportError::NothingToImport)?;
        if let Some(retired_by) = retired::import_id(&checkpoint) {
            return Self::finish_import(dir, vault_key, keys, &retired_by);
        }

        let directory = directory(&state, &keys)?;
        let mut import_id = [0u8; IMPORT_ID_LEN];
        getrandom::getrandom(&mut import_id).map_err(|_| VaultError::Kdf)?;
        let vault = Arc::new(Vault::stage_import(
            dir,
            Secret::HostKey(vault_key),
            &import_id,
        )?);
        let generation = checkpoint.generation;
        let client = Self::stage(&vault, keys, checkpoint, directory, &state)?;
        retire(old, generation, &import_id)?;
        vault.finish_import()?;
        Ok(client)
    }

    /// Opens the vault whose import retired the app's checkpoint before a
    /// crash or a failed write kept it from finishing.
    fn finish_import(
        dir: &Path,
        vault_key: &[u8; KEY_LEN],
        keys: HostKeys,
        retired_by: &[u8],
    ) -> Result<Self, ImportError> {
        let Some(staged) = Vault::staged_import(dir, vault_key)? else {
            return Err(ImportError::AlreadyImported);
        };
        if staged.import_id != retired_by {
            return Err(ImportError::AlreadyImported);
        }
        let client = Self::open_with_host_keys(Arc::new(staged.vault), keys)?;
        client.vault.finish_import()?;
        Ok(client)
    }

    /// Fills the staged vault and checks that a client runs on it.
    fn stage(
        vault: &Arc<Vault>,
        keys: HostKeys,
        checkpoint: SealedCheckpoint,
        directory: Directory,
        state: &ImportedState,
    ) -> Result<Self, ImportError> {
        let blocked = proto::ClientCheckpoint::decode(checkpoint.bytes.as_slice())
            .map_err(|_| ImportError::Store(StorageError::Corrupt))?
            .blocked_pairwise_members;
        SealedCheckpointStore::new(vault.clone())
            .adopt(checkpoint)
            .map_err(CoreError::from)?;
        directory.save(vault)?;
        let identity = HostIdentity::read(keys)?;
        identity.bind(vault)?;

        let mut client = Self::assemble(
            vault.clone(),
            ClientIdentity::Host(Arc::new(identity)),
            directory,
        )?;
        client
            .core
            .verify_identity()
            .map_err(|error| match error {
                CoreError::InvalidKey => VaultError::IdentityMismatch.into(),
                other => ClientError::from(other),
            })?;
        client.block_missing(&blocked)?;
        client.register_missing(&state.contacts)?;
        client.reconcile_contacts()?;
        client.note_relays()?;
        client.note_group_sends()?;
        client.finish_announcing_move()?;
        client.take_apart()?;
        Ok(client)
    }

    /// Commits once, so the store gives each chat its own file during the
    /// import, and not on the user's first message.
    pub(super) fn take_apart(&mut self) -> Result<(), ClientError> {
        self.execute(ClientCommand::acknowledge_effects(
            format!("import-take-apart:{}", super::new_uuid()),
            Vec::new(),
            Vec::new(),
        )?)
    }

    /// Blocks in the core whoever the app listed as blocked and the core let
    /// through.
    fn block_missing(&mut self, blocked: &[Vec<u8>]) -> Result<(), ClientError> {
        for entry in self.directory.blocked.clone() {
            let member = member_id(&entry.member_id)?;
            if !blocked.iter().any(|known| known == member.as_bytes()) {
                self.execute(ClientCommand::block_pairwise_contact(
                    format!("import-block:{}", super::new_uuid()),
                    member,
                )?)?;
            }
        }
        Ok(())
    }

    /// Registers the contacts the core does not know, as the app does when it
    /// unlocks. A request that waits for this user cannot be registered: it
    /// exists only in the core.
    fn register_missing(&mut self, contacts: &[ImportedContact]) -> Result<(), ClientError> {
        for imported in contacts {
            let member = card::verify(&imported.card)?.member_id;
            if self.core_relationship(&member)?.is_some() {
                continue;
            }
            let Some(contact) = self.find_by_member(&member).cloned() else {
                continue;
            };
            if contact.relationship == Relationship::IncomingRequest {
                self.directory
                    .contacts
                    .retain(|listed| listed.member_id != contact.member_id);
                self.save()?;
                continue;
            }
            self.change_contact(ContactChange::Add {
                contact,
                card: imported.card.clone(),
            })?;
        }
        Ok(())
    }
}

/// The app's lists as a directory, refused whole if any entry is malformed.
fn directory(state: &ImportedState, keys: &HostKeys) -> Result<Directory, ClientError> {
    validate_relays(&state.relays)?;
    let own = MemberId::of(
        &keys
            .ensure_public_key(pigeon_core::IdentityPurpose::Root)
            .map_err(|_| VaultError::KeysUnavailable)?,
    );
    let mut directory = Directory {
        name: card::sanitize_name(&state.name),
        relays: state.relays.clone(),
        dropped: state.dropped_relays.clone(),
        known_relays: state.former_relays.clone(),
        pending_move: state.announce_relays.then(super::new_uuid),
        ..Directory::default()
    };
    for entry in &state.blocked {
        directory.blocked.push(Blocked {
            member_id: hex::encode(member_id(&entry.member_id)?.as_bytes()),
            name: card::sanitize_name(&entry.name),
            account: None,
            devices: Vec::new(),
        });
    }
    for imported in &state.contacts {
        let card = card::verify(&imported.card)?;
        if card.member_id == own {
            return Err(ClientError::NotAllowed("a contact's card is this user's"));
        }
        let member_id = hex::encode(card.member_id.as_bytes());
        if directory.find_mut(&member_id).is_some() {
            return Err(ClientError::NotAllowed("a contact is listed twice"));
        }
        if imported.card_issued_at_ms > 0 {
            directory
                .card_updates
                .insert(member_id.clone(), imported.card_issued_at_ms);
        }
        directory.contacts.push(Contact {
            member_id,
            name: card::sanitize_name(&imported.name),
            relays: imported
                .relays
                .iter()
                .filter(|url| card::is_valid_relay_url(url))
                .cloned()
                .collect(),
            relationship: imported.relationship,
            trust: if imported.verified_in_person {
                TrustLevel::VerifiedInPerson
            } else {
                TrustLevel::Unverified
            },
            preferred_relay: imported
                .preferred_relay
                .clone()
                .filter(|url| imported.relays.contains(url) && card::is_valid_relay_url(url)),
            account: None,
        });
    }
    Ok(directory)
}

fn member_id(hex_id: &str) -> Result<MemberId, ClientError> {
    MemberId::from_bytes(&hex::decode(hex_id).unwrap_or_default())
        .map_err(|_| ClientError::UnknownContact(hex_id.to_owned()))
}

/// Swaps the app's checkpoint for the retired one. A store can fail after the
/// write landed, so a failure is settled by reading the store back.
fn retire(
    old: &mut dyn WholeStateStore,
    generation: u64,
    import_id: &[u8; IMPORT_ID_LEN],
) -> Result<(), ImportError> {
    let Err(error) = old.replace(generation, retired::checkpoint(generation + 1, import_id)) else {
        return Ok(());
    };
    match old.load() {
        Ok(Some(now)) if retired::import_id(&now).as_deref() == Some(import_id) => Ok(()),
        _ => Err(ImportError::Store(error)),
    }
}

/// The checkpoint left where the app's was. It holds no keys, only the id of
/// the import that took them.
mod retired {
    use super::*;

    const PREFIX: &str = "retired-by-import:";

    pub(super) fn checkpoint(generation: u64, import_id: &[u8]) -> SealedCheckpoint {
        let bytes = proto::ClientCheckpoint {
            version: RETIRED_VERSION,
            generation,
            applied_command_ids: vec![format!("{PREFIX}{}", hex::encode(import_id))],
            ..Default::default()
        }
        .encode_to_vec();
        SealedCheckpoint {
            generation,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        }
    }

    /// The id of the import that retired `checkpoint`, or `None` for a live one.
    pub(super) fn import_id(checkpoint: &SealedCheckpoint) -> Option<Vec<u8>> {
        let state = proto::ClientCheckpoint::decode(checkpoint.bytes.as_slice()).ok()?;
        if state.version != RETIRED_VERSION {
            return None;
        }
        let id = state.applied_command_ids.first()?.strip_prefix(PREFIX)?;
        hex::decode(id).ok()
    }
}
