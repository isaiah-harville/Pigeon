// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving a client to another device. The host carries the bytes over a
//! channel of its own.

use std::path::Path;
use std::sync::Arc;

use pigeon_client::client::Client;
use pigeon_client::vault::Secret;

use super::host_keys::{host_keys, vault_key};
use super::{
    HostKeysConfig, MessagingClient, MessagingConfig, MessagingError, exclude_from_backup,
    relay_tls,
};
use crate::PlatformIdentity;

#[uniffi::export]
impl MessagingClient {
    /// Everything another device needs to go on as this client. This one
    /// disconnects and refuses every change from then on, also after it is
    /// opened again, because two running copies would break every chat. Apply
    /// what background delivery spooled first. Exporting again gives the same
    /// state.
    ///
    /// Start the copy only after this device gave its own up: once the copy is
    /// stored there, call `erase_messaging_storage` here. Whoever has the
    /// bytes can read and send in every chat, so encrypt them to the other
    /// device and never write them to disk in the clear. Identity keys the
    /// host holds are not in them; move those too.
    pub fn export_state(&self) -> Result<Vec<u8>, MessagingError> {
        self.stop();
        self.with(|client| {
            let state = client.lock().expect("client lock").export_state()?;
            Ok(state.to_vec())
        })
    }

    /// Whether this client's state was exported, so it refuses every change.
    pub fn is_exported(&self) -> Result<bool, MessagingError> {
        self.read(|client| Ok(client.is_exported()))
    }

    /// Lets this client go on after `export_state`. Only when the other device
    /// will never start its copy.
    pub fn cancel_export(&self) -> Result<(), MessagingError> {
        self.change(Client::cancel_export)
    }

    /// Makes a client from `export_state`'s bytes in an empty storage
    /// directory, for a host whose client kept its keys in the vault. After a
    /// crash or an error, call it again while `messaging_identity_exists`
    /// returns false.
    #[uniffi::constructor]
    pub fn import_state(
        config: MessagingConfig,
        state: Vec<u8>,
    ) -> Result<Arc<Self>, MessagingError> {
        Self::import(
            &config.storage_dir,
            config.relay_ca_file,
            Secret::Passphrase(&config.passphrase),
            None,
            &state,
        )
    }

    /// `import_state` for a host that holds the vault key, and the identity
    /// keys if `identity` is given. Install the moved keys first.
    #[uniffi::constructor]
    pub fn import_state_with_host_keys(
        config: HostKeysConfig,
        identity: Option<Arc<dyn PlatformIdentity>>,
        state: Vec<u8>,
    ) -> Result<Arc<Self>, MessagingError> {
        let key = vault_key(config.vault_key)?;
        Self::import(
            &config.storage_dir,
            config.relay_ca_file,
            Secret::HostKey(&key),
            identity,
            &state,
        )
    }
}

impl MessagingClient {
    fn import(
        storage_dir: &str,
        relay_ca_file: Option<String>,
        secret: Secret,
        identity: Option<Arc<dyn PlatformIdentity>>,
        state: &[u8],
    ) -> Result<Arc<Self>, MessagingError> {
        let tls = relay_tls(relay_ca_file.as_deref())?;
        let storage = Path::new(storage_dir);
        std::fs::create_dir_all(storage).map_err(|error| MessagingError::Storage {
            message: error.to_string(),
        })?;
        exclude_from_backup(storage)?;
        let client = Client::import_state(storage, secret, identity.map(host_keys), state)?;
        Ok(Self::assemble(client, tls, relay_ca_file))
    }
}
