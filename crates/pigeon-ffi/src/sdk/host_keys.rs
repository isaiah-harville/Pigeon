// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Clients whose keys the host holds: the key that seals the vault, and
//! optionally the identity keys themselves (ADR 0022).

use std::path::Path;
use std::sync::Arc;

use pigeon_client::client::{self, Client};
use pigeon_client::identity::HostKeys;
use pigeon_client::vault::{Vault, KEY_LEN};
use zeroize::Zeroizing;

use super::{exclude_from_backup, relay_tls, MessagingClient, MessagingError};
use crate::client::ForeignIdentity;
use crate::PlatformIdentity;

/// Where the client keeps its vault, and the key that seals it.
#[derive(uniffi::Record)]
pub struct HostKeysConfig {
    /// A directory only this client uses.
    pub storage_dir: String,
    /// 32 random bytes the host made once and keeps in its platform key store.
    /// They stay in memory while the client is open.
    pub vault_key: Vec<u8>,
    /// A PEM file of extra root certificates for relays behind a private CA.
    pub relay_ca_file: Option<String>,
}

#[uniffi::export]
impl MessagingClient {
    /// Creates a client in a vault sealed under the host's key. With
    /// `identity`, the identity keys stay in the host's key store, which has
    /// made the root key already and makes each other key when first asked
    /// for it. Without it they are sealed in the vault.
    ///
    /// The client calls `identity` from its own threads and while it is busy,
    /// so `identity` must not call the client.
    #[uniffi::constructor]
    pub fn create_with_host_keys(
        config: HostKeysConfig,
        identity: Option<Arc<dyn PlatformIdentity>>,
        name: String,
        relays: Vec<String>,
    ) -> Result<Arc<Self>, MessagingError> {
        client::validate_relays(&relays)?;
        let key = vault_key(config.vault_key)?;
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let storage = Path::new(&config.storage_dir);
        let vault = Arc::new(Vault::create_with_key(storage, &key)?);
        exclude_from_backup(storage)?;
        let client = match identity {
            Some(identity) => {
                Client::create_with_host_keys(vault, host_keys(identity), &name, relays)?
            }
            None => Client::create(vault, &name, relays)?,
        };
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Opens a client made by `create_with_host_keys` or `import_app`, with
    /// the same kind of `identity`. Fails with `Refused` when `identity` holds
    /// other keys than the vault was made with. Its root key must be readable;
    /// the others may still be locked (see `keys_available`).
    #[uniffi::constructor]
    pub fn open_with_host_keys(
        config: HostKeysConfig,
        identity: Option<Arc<dyn PlatformIdentity>>,
    ) -> Result<Arc<Self>, MessagingError> {
        let key = vault_key(config.vault_key)?;
        let tls = relay_tls(config.relay_ca_file.as_deref())?;
        let storage = Path::new(&config.storage_dir);
        let vault = Arc::new(Vault::open_with_key(storage, &key)?);
        exclude_from_backup(storage)?;
        let client = match identity {
            Some(identity) => Client::open_with_host_keys(vault, host_keys(identity))?,
            None => Client::open(vault)?,
        };
        Ok(Self::assemble(client, tls, config.relay_ca_file))
    }

    /// Tells the client its host's identity keys are readable again, such as
    /// after an unlock. It finishes what a locked key stopped part way, and
    /// asks the relays again for anything the lock made it refuse.
    pub fn keys_available(&self) -> Result<(), MessagingError> {
        if self.change(Client::keys_available)? {
            self.restart()?;
        }
        Ok(())
    }
}

/// Deletes the vault in `storage_dir` for a user who erases their identity.
/// Close the client first. Erase the keys and any background delivery
/// directory too. After a crash or an error, call it again: until it succeeds,
/// nothing opens the vault and nothing can be created there.
#[uniffi::export]
pub fn erase_messaging_storage(storage_dir: String) -> Result<(), MessagingError> {
    Ok(Vault::erase(Path::new(&storage_dir))?)
}

pub(super) fn host_keys(platform: Arc<dyn PlatformIdentity>) -> HostKeys {
    Arc::new(ForeignIdentity { platform })
}

pub(super) fn vault_key(key: Vec<u8>) -> Result<Zeroizing<[u8; KEY_LEN]>, MessagingError> {
    let key = Zeroizing::new(key);
    match key.as_slice().try_into() {
        Ok(key) => Ok(Zeroizing::new(key)),
        Err(_) => Err(MessagingError::Invalid {
            message: format!("the vault key must be 32 random bytes, not {}", key.len()),
        }),
    }
}
