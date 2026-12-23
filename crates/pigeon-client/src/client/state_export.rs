// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving a client to another device. Two copies of one MLS state must never
//! both run: they would encrypt different messages under the same keys. So a
//! client that exported its state refuses every later change, also after it is
//! opened again, until the host cancels the export or erases the vault.
//!
//! The host carries the bytes, which open every chat, over a channel of its
//! own, and starts the copy only once this device has given its own up.

use std::path::Path;
use std::sync::Arc;

use pigeon_core::{Error as CoreError, PigeonClient, SealedCheckpoint, SigningPublicKey};
use prost::Message;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Client, ClientError};
use crate::directory::Directory;
use crate::identity::{
    ClientIdentity, HostIdentity, HostKeys, SEED_LABELS, SealedCheckpointStore, SealedIdentity,
};
use crate::vault::{Secret, Vault, VaultError};

const FORMAT: u32 = 1;

#[derive(Message)]
struct ExportedState {
    #[prost(uint32, tag = "1")]
    format: u32,
    /// Whose state it is.
    #[prost(bytes = "vec", tag = "2")]
    root_public_key: Vec<u8>,
    #[prost(uint64, tag = "3")]
    generation: u64,
    #[prost(bytes = "vec", tag = "4")]
    checkpoint: Vec<u8>,
    #[prost(bytes = "vec", tag = "5")]
    directory: Vec<u8>,
    /// The identity's seeds by vault label. Empty when the host's own key
    /// store holds them, and moves them itself.
    #[prost(message, repeated, tag = "6")]
    seeds: Vec<Seed>,
}

#[derive(Message)]
struct Seed {
    #[prost(string, tag = "1")]
    label: String,
    #[prost(bytes = "vec", tag = "2")]
    seed: Vec<u8>,
}

impl Client {
    /// Whether this client's state was exported, so it refuses every change.
    pub fn is_exported(&self) -> bool {
        self.directory.exported
    }

    pub(super) fn require_not_exported(&self) -> Result<(), ClientError> {
        if self.directory.exported {
            Err(ClientError::Exported)
        } else {
            Ok(())
        }
    }

    /// Everything another device needs to go on as this client, and the end of
    /// this one until [`Client::cancel_export`]. Stop the hub first, and apply
    /// what the spool holds: it is not part of the state. Neither is history
    /// the client keeps ([`crate::history`]). Exporting again, as after a crash,
    /// gives the same state.
    ///
    /// Whoever has the bytes can read and send in every chat. Unless the host
    /// holds the identity keys, they are in there too.
    pub fn export_state(&mut self) -> Result<Zeroizing<Vec<u8>>, ClientError> {
        if !self.directory.exported {
            self.directory.exported = true;
            if let Err(error) = self.directory.save(&self.vault) {
                self.directory.exported = false;
                return Err(error.into());
            }
        }
        let store = SealedCheckpointStore::new(self.vault.clone());
        let checkpoint = PigeonClient::new(store, self.identity.clone())?.whole_checkpoint()?;
        let mut directory = Directory::load(&self.vault)?;
        directory.exported = false;
        let mut seeds = Vec::new();
        if matches!(self.identity, ClientIdentity::Sealed(_)) {
            for label in self.vault.labels()? {
                if label.starts_with(SEED_LABELS) {
                    if let Some(seed) = self.vault.load(&label)? {
                        seeds.push(Seed {
                            label,
                            seed: seed.to_vec(),
                        });
                    }
                }
            }
        }
        let state = ExportedState {
            format: FORMAT,
            root_public_key: self.public_identity().to_vec(),
            generation: checkpoint.generation,
            checkpoint: checkpoint.bytes,
            directory: directory.encode()?.to_vec(),
            seeds,
        };
        Ok(Zeroizing::new(state.encode_to_vec()))
    }

    /// Lets this client go on after [`Client::export_state`]. Only when the
    /// exported copy will never run: the two would break every chat.
    pub fn cancel_export(&mut self) -> Result<(), ClientError> {
        if !self.directory.exported {
            return Ok(());
        }
        let mut directory = Directory::load(&self.vault)?;
        directory.exported = false;
        directory.save(&self.vault)?;
        self.directory = directory;
        self.settle_after_open()
    }

    /// Makes a client from [`Client::export_state`]'s bytes in a new vault in
    /// `dir`. `keys` is the host's key store when it holds the identity keys,
    /// which the host moved there first. It completes or leaves no vault
    /// behind; after a crash, call it again with the same bytes.
    pub fn import_state(
        dir: &Path,
        secret: Secret,
        keys: Option<HostKeys>,
        state: &[u8],
    ) -> Result<Self, ClientError> {
        let invalid = || ClientError::NotAllowed("that is not a Pigeon client's exported state");
        let mut state = ExportedState::decode(state).map_err(|_| invalid())?;
        if state.format != FORMAT {
            return Err(ClientError::NotAllowed(
                "this exported state is from another version of Pigeon; update both devices",
            ));
        }
        let root = SigningPublicKey::from_bytes(&state.root_public_key).map_err(|_| invalid())?;
        let directory = Directory::decode(&state.directory)?;
        let vault = Arc::new(Vault::stage_import(dir, secret, root.as_slice())?);
        if state.generation > 0 {
            let bytes = std::mem::take(&mut state.checkpoint);
            SealedCheckpointStore::new(vault.clone())
                .adopt(SealedCheckpoint {
                    generation: state.generation,
                    sha256: Sha256::digest(&bytes).into(),
                    bytes,
                })
                .map_err(CoreError::from)?;
        }
        directory.save(&vault)?;
        let identity = match keys {
            Some(keys) => {
                let identity = HostIdentity::read(keys)?;
                identity.bind(&vault)?;
                ClientIdentity::Host(Arc::new(identity))
            }
            None => {
                for Seed { label, seed } in &state.seeds {
                    if !label.starts_with(SEED_LABELS) || seed.len() != 32 {
                        return Err(invalid());
                    }
                    vault.store(label, seed)?;
                }
                ClientIdentity::Sealed(SealedIdentity::load(&vault).map_err(
                    |error| match error {
                        VaultError::NotInitialized => VaultError::NeedsHostIdentity,
                        error => error,
                    },
                )?)
            }
        };
        if identity.public() != root {
            return Err(VaultError::IdentityMismatch.into());
        }
        let mut client = Self::assemble(vault, identity, directory)?;
        client
            .core
            .verify_identity()
            .map_err(|error| match error {
                CoreError::InvalidKey => VaultError::IdentityMismatch.into(),
                other => ClientError::from(other),
            })?;
        client.settle_after_open()?;
        client.take_apart()?;
        client.vault.finish_import()?;
        Ok(client)
    }
}
