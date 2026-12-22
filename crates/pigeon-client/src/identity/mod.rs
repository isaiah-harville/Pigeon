// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client's long-term identity and its sealed checkpoint store.
//!
//! The ML-DSA-65 root key is Pigeon's identity: its digest is the member id,
//! it signs the MLS leaf key, and it signs relay mailbox challenges. A second
//! ML-DSA-65 key signs MLS messages, and each group gets its own relay
//! capability and recovery keys, made on first use. They live sealed in the
//! vault ([`SealedIdentity`]) or in the host's platform key store
//! ([`HostIdentity`]). Either way `pigeon-core` reaches them only through its
//! `SecureIdentity` boundary and never sees a seed.

mod checkpoint;
mod host;
mod sealed;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use pigeon_core::{
    mailbox_challenge_transcript, IdentityError, IdentityPurpose, SecureIdentity, Signature,
    SigningPublicKey,
};
use zeroize::Zeroizing;

pub use checkpoint::SealedCheckpointStore;
pub use host::{HostIdentity, HostKeys};
pub use sealed::SealedIdentity;

use crate::vault::VaultError;

pub(crate) const IDENTITY_LABEL: &str = "identity.mldsa65";
pub(crate) const MLS_IDENTITY_LABEL: &str = "identity.mls.mldsa65";
pub(crate) const HOST_IDENTITY_LABEL: &str = "identity.host";
/// What every sealed seed's label starts with.
pub(crate) const SEED_LABELS: &str = "identity.";

#[derive(Clone, Debug)]
pub enum ClientIdentity {
    Sealed(SealedIdentity),
    Host(Arc<HostIdentity>),
}

impl ClientIdentity {
    pub fn public(&self) -> SigningPublicKey {
        match self {
            Self::Sealed(identity) => identity.public(),
            Self::Host(identity) => identity.public(),
        }
    }

    pub fn sign_mailbox_challenge(&self, nonce: &[u8; 32]) -> Result<Signature, IdentityError> {
        self.sign(IdentityPurpose::Relay, &mailbox_challenge_transcript(nonce))
    }

    /// The root key's seed, or `None` when the host's key store holds it.
    pub fn root_seed(&self) -> Result<Option<Zeroizing<[u8; 32]>>, VaultError> {
        match self {
            Self::Sealed(identity) => identity.root_seed().map(Some),
            Self::Host(_) => Ok(None),
        }
    }
}

impl SecureIdentity for ClientIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        match self {
            Self::Sealed(identity) => identity.ensure_public_key(purpose),
            Self::Host(identity) => identity.ensure_public_key(purpose),
        }
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        match self {
            Self::Sealed(identity) => SecureIdentity::sign(identity, purpose, message),
            Self::Host(identity) => identity.sign(purpose, message),
        }
    }
}
