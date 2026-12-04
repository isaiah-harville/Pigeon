//! What a Pigeon MLS leaf says about its member.
//!
//! The credential is only the member id, a SHA-384 digest of the root key, so
//! the copies of it OpenMLS keeps for every past epoch stay 48 bytes. The full
//! root key, its signature over the leaf's ML-DSA-65 signature key, and the
//! member's group capability and recovery keys ride in the leaf node extension
//! `0xf002`, which only the current tree holds. The group context names
//! members by id, so every member can check the whole roster against the tree
//! it already has.

use openmls::prelude::*;
use prost::Message;
use sha2::{Digest, Sha384};

use super::GroupMemberKeys;
use super::mls::MlsIdentityBinding;
use super::signing::{Signature, SigningPublicKey};
use crate::Error;
use crate::group::GroupId;
use crate::wire::{decode_bounded, proto};

pub(crate) const LEAF_BINDING_EXTENSION_TYPE_ID: u16 = 0xf002;
const MEMBER_ID_BYTES: usize = 48;
const MEMBER_ID_DOMAIN: &[u8] = b"pigeon.mls.member-id.v1";
const LEAF_BINDING_VERSION: u32 = 1;
const MAX_LEAF_BINDING_BYTES: usize = 16 * 1024;

/// SHA-384 of the domain string and a member's ML-DSA-65 root public key.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct MemberId([u8; MEMBER_ID_BYTES]);

impl MemberId {
    pub fn of(root: &SigningPublicKey) -> Self {
        let mut hasher = Sha384::new();
        hasher.update(MEMBER_ID_DOMAIN);
        hasher.update(root.as_bytes());
        Self(hasher.finalize().into())
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        bytes.try_into().map(Self).map_err(|_| Error::InvalidKey)
    }

    pub fn as_bytes(&self) -> &[u8; MEMBER_ID_BYTES] {
        &self.0
    }

    pub(crate) fn from_credential(credential: &Credential) -> Result<Self, Error> {
        if credential.credential_type() != CredentialType::Basic {
            return Err(Error::InvalidKey);
        }
        Self::from_bytes(credential.serialized_content())
    }

    pub(crate) fn credential(&self) -> Credential {
        BasicCredential::new(self.0.to_vec()).into()
    }
}

/// A leaf's verified binding: the root key signed the leaf's signature key,
/// and the credential is that root key's member id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MlsLeafBinding {
    root_public_key: SigningPublicKey,
    binding_signature: Signature,
    capability_public_key: SigningPublicKey,
    recovery_public_key: SigningPublicKey,
    member_keys_signature: Signature,
}

impl MlsLeafBinding {
    pub(crate) fn new(
        binding: &MlsIdentityBinding,
        member_keys: &GroupMemberKeys,
    ) -> Result<Self, Error> {
        if binding.root_public_key() != member_keys.member_identity() {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            root_public_key: binding.root_public_key(),
            binding_signature: binding.signature(),
            capability_public_key: member_keys.capability_public_key(),
            recovery_public_key: member_keys.recovery_public_key(),
            member_keys_signature: member_keys.binding_signature(),
        })
    }

    pub(crate) fn extensions(&self) -> Result<Extensions<LeafNode>, Error> {
        Extensions::single(Extension::Unknown(
            LEAF_BINDING_EXTENSION_TYPE_ID,
            UnknownExtension(self.encode()),
        ))
        .map_err(|_| Error::Serialization)
    }

    /// Parses a leaf's binding extension and checks it against the leaf's
    /// credential and signature key. The member keys are checked later, against
    /// the owner, when the policy that lists this member is validated.
    pub(crate) fn from_leaf(leaf: &LeafNode) -> Result<Self, Error> {
        let extension = leaf
            .extensions()
            .unknown(LEAF_BINDING_EXTENSION_TYPE_ID)
            .ok_or(Error::InvalidKey)?;
        let binding = Self::decode(&extension.0)?;
        let mls_public_key = SigningPublicKey::from_bytes(leaf.signature_key().as_slice())?;
        MlsIdentityBinding::from_parts(
            binding.root_public_key,
            mls_public_key,
            binding.binding_signature,
        )
        .verify()?;
        if MemberId::from_credential(leaf.credential())? != binding.member_id() {
            return Err(Error::InvalidSignature);
        }
        Ok(binding)
    }

    pub(crate) fn member_id(&self) -> MemberId {
        MemberId::of(&self.root_public_key)
    }

    pub(crate) fn root_public_key(&self) -> SigningPublicKey {
        self.root_public_key
    }

    /// The member's keys for `group_id`, as the owner `intended_creator` must
    /// have received them. [`GroupMemberKeys::verify`] checks the signature.
    pub(crate) fn member_keys(
        &self,
        group_id: GroupId,
        intended_creator: SigningPublicKey,
    ) -> GroupMemberKeys {
        GroupMemberKeys::from_parts(
            group_id,
            intended_creator,
            self.root_public_key,
            self.capability_public_key,
            self.recovery_public_key,
            self.member_keys_signature,
        )
    }

    fn encode(&self) -> Vec<u8> {
        proto::MlsLeafBinding {
            version: LEAF_BINDING_VERSION,
            root_public_key: self.root_public_key.to_vec(),
            binding_signature: self.binding_signature.to_vec(),
            capability_public_key: self.capability_public_key.to_vec(),
            recovery_public_key: self.recovery_public_key.to_vec(),
            member_keys_signature: self.member_keys_signature.to_vec(),
        }
        .encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let binding: proto::MlsLeafBinding = decode_bounded(
            bytes,
            MAX_LEAF_BINDING_BYTES,
            Error::ResourceLimit("MLS leaf binding bytes"),
            Error::Serialization,
        )?;
        crate::wire::check_version("MLS leaf binding", binding.version, LEAF_BINDING_VERSION)?;
        Ok(Self {
            root_public_key: SigningPublicKey::from_bytes(&binding.root_public_key)?,
            binding_signature: Signature::from_bytes(&binding.binding_signature)?,
            capability_public_key: SigningPublicKey::from_bytes(&binding.capability_public_key)?,
            recovery_public_key: SigningPublicKey::from_bytes(&binding.recovery_public_key)?,
            member_keys_signature: Signature::from_bytes(&binding.member_keys_signature)?,
        })
    }
}
