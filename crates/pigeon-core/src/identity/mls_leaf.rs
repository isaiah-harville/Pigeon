//! What a Pigeon MLS leaf says about its member.
//!
//! The credential is only the member id, a SHA-384 digest of the root key, so
//! the copies of it OpenMLS keeps for every past epoch stay 48 bytes. The full
//! root key and its signature over the leaf's ML-DSA-65 signature key ride in
//! the leaf node extension `0xf002`, which only the current tree holds. A
//! group leaf adds the member's group capability and recovery keys, and the
//! group context names members by id, so every member can check the whole
//! roster against the tree it already has. A pairwise leaf instead names the
//! one peer it was made for, so a 1:1 KeyPackage cannot join a group and a
//! group KeyPackage cannot open a 1:1 chat.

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

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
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
    scope: LeafScope,
}

/// What the leaf was issued for. Exactly one scope is encoded on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LeafScope {
    Group(Box<GroupLeafKeys>),
    Pairwise { peer: MemberId, issued_at_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupLeafKeys {
    capability_public_key: SigningPublicKey,
    recovery_public_key: SigningPublicKey,
    member_keys_signature: Signature,
    person: Option<[u8; 32]>,
}

impl MlsLeafBinding {
    pub(crate) fn new(
        binding: &MlsIdentityBinding,
        member_keys: &GroupMemberKeys,
        person: Option<[u8; 32]>,
    ) -> Result<Self, Error> {
        if binding.root_public_key() != member_keys.member_identity() {
            return Err(Error::InvalidSignature);
        }
        Ok(Self {
            root_public_key: binding.root_public_key(),
            binding_signature: binding.signature(),
            scope: LeafScope::Group(Box::new(GroupLeafKeys {
                capability_public_key: member_keys.capability_public_key(),
                recovery_public_key: member_keys.recovery_public_key(),
                member_keys_signature: member_keys.binding_signature(),
                person,
            })),
        })
    }

    /// A leaf for a two-member chat with `peer` only, issued at
    /// `issued_at_ms` on the issuer's clock.
    pub(crate) fn pairwise(
        binding: &MlsIdentityBinding,
        peer: MemberId,
        issued_at_ms: u64,
    ) -> Self {
        Self {
            root_public_key: binding.root_public_key(),
            binding_signature: binding.signature(),
            scope: LeafScope::Pairwise { peer, issued_at_ms },
        }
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
    /// have received them, or `None` for a pairwise leaf.
    /// [`GroupMemberKeys::verify`] checks the signature.
    pub(crate) fn member_keys(
        &self,
        group_id: GroupId,
        intended_creator: SigningPublicKey,
    ) -> Option<GroupMemberKeys> {
        match &self.scope {
            LeafScope::Group(keys) => Some(GroupMemberKeys::from_parts(
                group_id,
                intended_creator,
                self.root_public_key,
                keys.capability_public_key,
                keys.recovery_public_key,
                keys.member_keys_signature,
            )),
            LeafScope::Pairwise { .. } => None,
        }
    }

    /// The account a group leaf's device says it belongs to, as a person id. The
    /// leaf's own signature covers it.
    pub(crate) fn person(&self) -> Option<[u8; 32]> {
        match &self.scope {
            LeafScope::Group(keys) => keys.person,
            LeafScope::Pairwise { .. } => None,
        }
    }

    /// The one peer a pairwise leaf was issued for and when, or `None` for a
    /// group leaf.
    pub(crate) fn pairwise_peer(&self) -> Option<(MemberId, u64)> {
        match self.scope {
            LeafScope::Pairwise { peer, issued_at_ms } => Some((peer, issued_at_ms)),
            LeafScope::Group(_) => None,
        }
    }

    fn encode(&self) -> Vec<u8> {
        let mut wire = proto::MlsLeafBinding {
            version: LEAF_BINDING_VERSION,
            root_public_key: self.root_public_key.to_vec(),
            binding_signature: self.binding_signature.to_vec(),
            ..Default::default()
        };
        match &self.scope {
            LeafScope::Group(keys) => {
                wire.capability_public_key = keys.capability_public_key.to_vec();
                wire.recovery_public_key = keys.recovery_public_key.to_vec();
                wire.member_keys_signature = keys.member_keys_signature.to_vec();
                wire.person_id = keys.person.map_or_else(Vec::new, |person| person.to_vec());
            }
            LeafScope::Pairwise { peer, issued_at_ms } => {
                wire.pairwise_peer = peer.as_bytes().to_vec();
                wire.pairwise_issued_at_ms = *issued_at_ms;
            }
        }
        wire.encode_to_vec()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let binding: proto::MlsLeafBinding = decode_bounded(
            bytes,
            MAX_LEAF_BINDING_BYTES,
            Error::ResourceLimit("MLS leaf binding bytes"),
            Error::MalformedBundle,
        )?;
        crate::wire::check_version("MLS leaf binding", binding.version, LEAF_BINDING_VERSION)?;
        let group_fields_empty = binding.capability_public_key.is_empty()
            && binding.recovery_public_key.is_empty()
            && binding.member_keys_signature.is_empty()
            && binding.person_id.is_empty();
        if binding.pairwise_peer.is_empty() && binding.pairwise_issued_at_ms != 0 {
            return Err(Error::MalformedBundle);
        }
        let scope = match (binding.pairwise_peer.is_empty(), group_fields_empty) {
            (true, false) => LeafScope::Group(Box::new(GroupLeafKeys {
                capability_public_key: SigningPublicKey::from_bytes(
                    &binding.capability_public_key,
                )?,
                recovery_public_key: SigningPublicKey::from_bytes(&binding.recovery_public_key)?,
                member_keys_signature: Signature::from_bytes(&binding.member_keys_signature)?,
                person: match binding.person_id.as_slice() {
                    [] => None,
                    person => Some(person.try_into().map_err(|_| Error::MalformedBundle)?),
                },
            })),
            (false, true) => LeafScope::Pairwise {
                peer: MemberId::from_bytes(&binding.pairwise_peer)?,
                issued_at_ms: binding.pairwise_issued_at_ms,
            },
            _ => return Err(Error::MalformedBundle),
        };
        Ok(Self {
            root_public_key: SigningPublicKey::from_bytes(&binding.root_public_key)?,
            binding_signature: Signature::from_bytes(&binding.binding_signature)?,
            scope,
        })
    }
}
