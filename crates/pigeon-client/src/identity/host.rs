// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Identity keys that stay in the host's platform key store. The vault keeps
//! only their public halves, sealed, so it opens with the keys it was made
//! with and no others: running a chat's MLS state under another identity
//! would break the chat for good.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pigeon_core::{
    IdentityError, IdentityPurpose, SIGNING_PUBLIC_KEY_BYTES, SecureIdentity, Signature,
    SigningPublicKey,
};

use super::{HOST_IDENTITY_LABEL, IDENTITY_LABEL};
use crate::vault::{Vault, VaultError};

/// A host's signer. It makes a purpose's key on the first
/// `ensure_public_key`, keeps every key as readable as the host's own rules
/// allow, and answers [`IdentityError::Unavailable`] while it cannot read one.
/// The client calls it with its own lock held, so it must not call the client.
pub type HostKeys = Arc<dyn SecureIdentity>;

pub struct HostIdentity {
    keys: HostKeys,
    root: SigningPublicKey,
    mls: SigningPublicKey,
    /// Whether this run compared the key store's MLS key with `mls`. The key
    /// can be out of reach when the vault opens.
    mls_checked: AtomicBool,
}

impl std::fmt::Debug for HostIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostIdentity")
            .field("public", &hex::encode(self.root))
            .finish()
    }
}

impl HostIdentity {
    /// Reads the host's root and MLS public keys, making the MLS key if the
    /// host has none.
    pub(crate) fn read(keys: HostKeys) -> Result<Self, VaultError> {
        let root = public_key(&keys, IdentityPurpose::Root)?;
        let mls = public_key(&keys, IdentityPurpose::Mls)?;
        if root == mls {
            return Err(VaultError::Corrupt(
                "the host's root and MLS keys are the same key",
            ));
        }
        Ok(Self {
            keys,
            root,
            mls,
            mls_checked: AtomicBool::new(true),
        })
    }

    /// Binds a vault to these keys. A vault that holds the binding holds
    /// everything else, as with a sealed root key.
    pub(crate) fn bind(&self, vault: &Vault) -> Result<(), VaultError> {
        vault.store(
            HOST_IDENTITY_LABEL,
            &[self.root.as_ref(), self.mls.as_ref()].concat(),
        )
    }

    /// The identity `vault` was bound to, checked against `keys`. This is also
    /// the vault's key check.
    pub(crate) fn load(vault: &Vault, keys: HostKeys) -> Result<Self, VaultError> {
        let Some(binding) = vault.load(HOST_IDENTITY_LABEL)? else {
            return Err(match vault.load(IDENTITY_LABEL)? {
                Some(_) => VaultError::HoldsIdentity,
                None => VaultError::NotInitialized,
            });
        };
        let corrupt = || VaultError::Corrupt("host identity");
        let (root, mls) = binding
            .split_at_checked(SIGNING_PUBLIC_KEY_BYTES)
            .ok_or_else(corrupt)?;
        let identity = Self {
            keys,
            root: SigningPublicKey::from_bytes(root).map_err(|_| corrupt())?,
            mls: SigningPublicKey::from_bytes(mls).map_err(|_| corrupt())?,
            mls_checked: AtomicBool::default(),
        };
        if public_key(&identity.keys, IdentityPurpose::Root)? != identity.root {
            return Err(VaultError::IdentityMismatch);
        }
        match public_key(&identity.keys, IdentityPurpose::Mls) {
            Ok(mls) if mls == identity.mls => identity.mls_checked.store(true, Ordering::Relaxed),
            Ok(_) => return Err(VaultError::IdentityMismatch),
            Err(_) => {}
        }
        Ok(identity)
    }

    pub fn public(&self) -> SigningPublicKey {
        self.root
    }

    fn check_mls(&self) -> Result<(), IdentityError> {
        if self.mls_checked.load(Ordering::Relaxed) {
            return Ok(());
        }
        if self.keys.ensure_public_key(IdentityPurpose::Mls)? != self.mls {
            return Err(IdentityError::SigningFailed);
        }
        self.mls_checked.store(true, Ordering::Relaxed);
        Ok(())
    }
}

fn public_key(keys: &HostKeys, purpose: IdentityPurpose) -> Result<SigningPublicKey, VaultError> {
    keys.ensure_public_key(purpose)
        .map_err(|_| VaultError::KeysUnavailable)
}

impl SecureIdentity for HostIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        match purpose {
            IdentityPurpose::Root | IdentityPurpose::Relay => Ok(self.root),
            IdentityPurpose::Mls => self.check_mls().map(|()| self.mls),
            scoped => self.keys.ensure_public_key(scoped),
        }
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        if purpose == IdentityPurpose::Mls {
            self.check_mls()?;
        }
        self.keys.sign(purpose, message)
    }
}
