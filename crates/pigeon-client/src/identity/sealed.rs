// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Identity keys sealed in the vault, for a host with no platform key store:
//! the terminal client, a server, or an app with a passphrase vault.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pigeon_core::{
    IdentityError, IdentityPurpose, SecureIdentity, Signature, SigningKeypair, SigningPublicKey,
};
use zeroize::Zeroizing;

use super::{HOST_IDENTITY_LABEL, IDENTITY_LABEL, MLS_IDENTITY_LABEL};
use crate::vault::{Vault, VaultError};

#[derive(Clone)]
pub struct SealedIdentity {
    key: Arc<SigningKeypair>,
    mls: Arc<SigningKeypair>,
    vault: Arc<Vault>,
    /// Group-scoped keys loaded or made so far, by vault label.
    scoped: Arc<Mutex<HashMap<String, Arc<SigningKeypair>>>>,
}

impl std::fmt::Debug for SealedIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedIdentity")
            .field("public", &hex::encode(self.public()))
            .finish()
    }
}

impl SealedIdentity {
    /// Generates a fresh identity and seals it, the root key last: a vault
    /// that holds the root key holds everything else. Never overwrites an
    /// existing one.
    pub fn create(vault: &Arc<Vault>) -> Result<Self, VaultError> {
        if Self::exists(vault)? {
            return Err(VaultError::AlreadyExists);
        }
        let mls = fresh_key(vault, MLS_IDENTITY_LABEL)?;
        let root = fresh_key(vault, IDENTITY_LABEL)?;
        Ok(Self::assemble(root, mls, vault))
    }

    pub(crate) fn exists(vault: &Vault) -> Result<bool, VaultError> {
        Ok(vault.load(IDENTITY_LABEL)?.is_some())
    }

    /// Unseals the identity; this is also the vault's passphrase check.
    pub fn load(vault: &Arc<Vault>) -> Result<Self, VaultError> {
        let Some(root) = stored_key(vault, IDENTITY_LABEL)? else {
            return Err(match vault.load(HOST_IDENTITY_LABEL)? {
                Some(_) => VaultError::NeedsHostIdentity,
                None => VaultError::NotInitialized,
            });
        };
        let mls = stored_key(vault, MLS_IDENTITY_LABEL)?
            .ok_or(VaultError::Corrupt("the MLS signing key is missing"))?;
        Ok(Self::assemble(root, mls, vault))
    }

    fn assemble(root: SigningKeypair, mls: SigningKeypair, vault: &Arc<Vault>) -> Self {
        Self {
            key: Arc::new(root),
            mls: Arc::new(mls),
            vault: vault.clone(),
            scoped: Arc::default(),
        }
    }

    /// A group's capability or recovery key: the sealed one, or a new one
    /// sealed before it is first used. Matches the app's per-group Keychain
    /// keys in `CoreIdentityProvider`.
    fn scoped_key(&self, purpose: IdentityPurpose) -> Result<Arc<SigningKeypair>, IdentityError> {
        let (group_id, suffix) = match purpose {
            IdentityPurpose::GroupCapability(group_id) => (group_id, "capability"),
            IdentityPurpose::GroupRecovery(group_id) => (group_id, "recovery"),
            _ => return Err(IdentityError::Unavailable),
        };
        let label = format!("identity.group.{}.{suffix}.mldsa65", hex::encode(group_id));
        let mut scoped = self.scoped.lock().unwrap();
        if let Some(key) = scoped.get(&label) {
            return Ok(key.clone());
        }
        let key = match stored_key(&self.vault, &label) {
            Ok(Some(key)) => key,
            Ok(None) => fresh_key(&self.vault, &label).map_err(|_| IdentityError::Unavailable)?,
            Err(_) => return Err(IdentityError::Unavailable),
        };
        let key = Arc::new(key);
        scoped.insert(label, key.clone());
        Ok(key)
    }

    pub fn public(&self) -> SigningPublicKey {
        self.key.public_key()
    }

    pub fn sign(&self, message: &[u8]) -> Signature {
        self.key.sign(message)
    }

    /// The root key's seed, unsealed from the vault.
    pub fn root_seed(&self) -> Result<Zeroizing<[u8; 32]>, VaultError> {
        stored_seed(&self.vault, IDENTITY_LABEL)?.ok_or(VaultError::NotInitialized)
    }
}

fn fresh_key(vault: &Vault, label: &str) -> Result<SigningKeypair, VaultError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(seed.as_mut()).map_err(|_| VaultError::Kdf)?;
    vault.store(label, seed.as_ref())?;
    Ok(SigningKeypair::from_seed(&seed))
}

fn stored_key(vault: &Vault, label: &str) -> Result<Option<SigningKeypair>, VaultError> {
    Ok(stored_seed(vault, label)?.map(|seed| SigningKeypair::from_seed(&seed)))
}

fn stored_seed(vault: &Vault, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, VaultError> {
    let Some(seed) = vault.load(label)? else {
        return Ok(None);
    };
    let seed = seed
        .as_slice()
        .try_into()
        .map_err(|_| VaultError::Corrupt("identity seed length"))?;
    Ok(Some(Zeroizing::new(seed)))
}

/// The root key serves the root and relay purposes, the MLS key the MLS
/// purpose, and each group its own capability and recovery keys, matching the
/// iOS `CoreIdentityProvider`.
impl SecureIdentity for SealedIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(self.public()),
            IdentityPurpose::Mls => Ok(self.mls.public_key()),
            scoped => Ok(self.scoped_key(scoped)?.public_key()),
        }
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => {
                Ok(SealedIdentity::sign(self, message))
            }
            IdentityPurpose::Mls => Ok(self.mls.sign(message)),
            scoped => Ok(self.scoped_key(scoped)?.sign(message)),
        }
    }
}
