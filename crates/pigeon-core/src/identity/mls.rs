use std::cell::OnceCell;

use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use openmls_traits::signatures::{Signer as OpenMlsSigner, SignerError};
use prost::Message;
use sha2::{Digest, Sha256};
use tls_codec::{Deserialize, Serialize};

use super::mls_leaf::{LEAF_BINDING_EXTENSION_TYPE_ID, MemberId, MlsLeafBinding};
use super::signing::{Signature, SigningPublicKey};
use super::{GroupMemberKeys, IdentityError, IdentityPurpose, SecureIdentity};
use crate::Error;
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{MAX_MLS_OBJECT_BYTES, decode_bounded, fixed, proto};

const BINDING_DOMAIN: &[u8] = b"pigeon.identity.mls.v1";
const RESERVATION_DOMAIN: &[u8] = b"pigeon.mls.key-package.consumer.v1";
const BINDING_VERSION: u32 = 2;
/// The only MLS ciphersuite Pigeon creates, joins, or accepts: `0x0051`,
/// ML-KEM-768, AES-256-GCM, SHA-384, ML-DSA-65 (ADR 0002).
pub(crate) const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65;
const CIPHERSUITE_ID: u16 = CIPHERSUITE as u16;
/// The policy of a group whose members are single devices.
pub(crate) const POLICY_EXTENSION_TYPE_ID: u16 = 0xf001;
/// The GroupInfo extension in a Welcome that says where its members start to
/// read the group's order.
pub(crate) const ORDER_START_EXTENSION_TYPE_ID: u16 = 0xf004;
/// The policy of a group whose members are persons. It has its own extension,
/// so OpenMLS itself keeps out a client that does not know it (RFC 9420,
/// sections 7.2 and 11.1).
pub(crate) const PERSONS_POLICY_EXTENSION_TYPE_ID: u16 = 0xf003;

/// The policy of a group whose members are linked people (ADR 0024).
pub(crate) const LINKED_POLICY_EXTENSION_TYPE_ID: u16 = 0xf005;
pub(crate) const POLICY_EXTENSION_TYPE_IDS: [u16; 3] = [
    POLICY_EXTENSION_TYPE_ID,
    PERSONS_POLICY_EXTENSION_TYPE_ID,
    LINKED_POLICY_EXTENSION_TYPE_ID,
];

/// Which groups a leaf is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeafSupport {
    /// Groups of devices only.
    Devices,
    /// Groups of persons as well, in which this device says it belongs to the
    /// account with this person id, or to none.
    Persons(Option<[u8; 32]>),
    /// Groups of linked people as well, in which this device says it is one of the
    /// linked person's with this id, or on its own.
    Linked(Option<[u8; 32]>),
}

impl LeafSupport {
    pub(crate) fn person(self) -> Option<[u8; 32]> {
        match self {
            Self::Devices => None,
            Self::Persons(person) | Self::Linked(person) => person,
        }
    }

    fn policy_extension(self) -> Option<u16> {
        match self {
            Self::Devices => None,
            Self::Persons(_) => Some(PERSONS_POLICY_EXTENSION_TYPE_ID),
            Self::Linked(_) => Some(LINKED_POLICY_EXTENSION_TYPE_ID),
        }
    }

    /// Reads what a leaf that names `person` is for from its capabilities.
    pub(super) fn of_leaf(extensions: &[ExtensionType], person: Option<[u8; 32]>) -> Self {
        let kinds = [Self::Linked(person), Self::Persons(person)];
        let is_named = |kind: &Self| {
            kind.policy_extension()
                .is_some_and(|id| extensions.contains(&ExtensionType::Unknown(id)))
        };
        kinds.into_iter().find(is_named).unwrap_or(Self::Devices)
    }
}

/// Leaf capabilities for every Pigeon KeyPackage and group: suite `0x0051`
/// only, the policy and leaf binding extensions, and basic credentials.
pub(crate) fn leaf_capabilities(support: LeafSupport) -> Capabilities {
    let mut extensions = pigeon_extension_types(POLICY_EXTENSION_TYPE_ID);
    extensions.extend(support.policy_extension().map(ExtensionType::Unknown));
    Capabilities::builder()
        .ciphersuites(vec![CIPHERSUITE])
        .extensions(extensions)
        .credentials(vec![CredentialType::Basic])
        .build()
}

/// The extensions a group whose policy rides in `policy` requires.
pub(crate) fn pigeon_extension_types(policy: u16) -> Vec<ExtensionType> {
    vec![
        ExtensionType::Unknown(policy),
        ExtensionType::Unknown(LEAF_BINDING_EXTENSION_TYPE_ID),
    ]
}

/// Refuses any MLS object on a suite other than `0x0051`.
pub(crate) fn require_ciphersuite(ciphersuite: Ciphersuite) -> Result<(), Error> {
    if ciphersuite == CIPHERSUITE {
        Ok(())
    } else {
        Err(Error::UnsupportedCiphersuite(ciphersuite as u16))
    }
}

/// Signs for OpenMLS with the platform's MLS key, and remembers why signing
/// failed, which OpenMLS's own errors do not say.
pub(crate) struct PlatformMlsSigner<'a, I: SecureIdentity> {
    identity: &'a I,
    failure: OnceCell<IdentityError>,
}

impl<'a, I: SecureIdentity> PlatformMlsSigner<'a, I> {
    pub(crate) fn new(identity: &'a I) -> Self {
        Self {
            identity,
            failure: OnceCell::new(),
        }
    }

    /// The error for an OpenMLS `operation` that failed with this signer: the
    /// platform's own when signing failed, such as on a locked device, and
    /// OpenMLS's refusal otherwise.
    pub(crate) fn refused(&self, operation: &'static str) -> Error {
        match self.failure.get() {
            Some(failure) => Error::Identity(failure.clone()),
            None => Error::Mls(operation),
        }
    }
}

impl<I: SecureIdentity> OpenMlsSigner for PlatformMlsSigner<'_, I> {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        self.identity
            .sign(IdentityPurpose::Mls, payload)
            .map(|signature| signature.to_vec())
            .map_err(|failure| {
                self.failure.get_or_init(|| failure);
                SignerError::SigningError
            })
    }

    fn signature_scheme(&self) -> SignatureScheme {
        SignatureScheme::MLDSA65
    }
}

/// The root key's signature over the ML-DSA-65 MLS leaf signature key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlsIdentityBinding {
    version: u32,
    ciphersuite: u16,
    root_public_key: SigningPublicKey,
    mls_public_key: SigningPublicKey,
    signature: Signature,
}

impl MlsIdentityBinding {
    pub fn create(identity: &impl SecureIdentity) -> Result<Self, Error> {
        let root_public_key = identity.ensure_public_key(IdentityPurpose::Root)?;
        let mls_public_key = identity.ensure_public_key(IdentityPurpose::Mls)?;
        if root_public_key == mls_public_key {
            return Err(Error::InvalidKey);
        }
        let message = binding_message(root_public_key, mls_public_key);
        let signature = identity.sign(IdentityPurpose::Root, &message)?;
        Ok(Self::from_parts(root_public_key, mls_public_key, signature))
    }

    pub(crate) fn from_parts(
        root_public_key: SigningPublicKey,
        mls_public_key: SigningPublicKey,
        signature: Signature,
    ) -> Self {
        Self {
            version: BINDING_VERSION,
            ciphersuite: CIPHERSUITE_ID,
            root_public_key,
            mls_public_key,
            signature,
        }
    }

    pub fn verify(&self) -> Result<(), Error> {
        if self.version != BINDING_VERSION {
            return Err(Error::UnsupportedVersion {
                kind: "MLS identity binding",
                version: self.version,
            });
        }
        if self.ciphersuite != CIPHERSUITE_ID {
            return Err(Error::UnsupportedCiphersuite(self.ciphersuite));
        }
        if self.root_public_key == self.mls_public_key {
            return Err(Error::InvalidKey);
        }
        self.root_public_key.verify(
            &binding_message(self.root_public_key, self.mls_public_key),
            &self.signature,
        )
    }

    pub fn root_public_key(&self) -> SigningPublicKey {
        self.root_public_key
    }

    pub fn mls_public_key(&self) -> SigningPublicKey {
        self.mls_public_key
    }

    pub(crate) fn signature(&self) -> Signature {
        self.signature
    }

    pub(crate) fn credential_with_key(&self) -> CredentialWithKey {
        CredentialWithKey {
            credential: MemberId::of(&self.root_public_key).credential(),
            signature_key: self.mls_public_key.to_vec().into(),
        }
    }

    fn to_proto(&self) -> proto::MlsIdentityBinding {
        proto::MlsIdentityBinding {
            version: self.version,
            ciphersuite: u32::from(self.ciphersuite),
            root_public_key: self.root_public_key.to_vec(),
            mls_public_key: self.mls_public_key.to_vec(),
            signature: self.signature.to_vec(),
        }
    }

    fn from_proto(binding: proto::MlsIdentityBinding) -> Result<Self, Error> {
        Ok(Self {
            version: binding.version,
            ciphersuite: u16::try_from(binding.ciphersuite).map_err(|_| Error::InvalidKey)?,
            root_public_key: SigningPublicKey::from_bytes(&binding.root_public_key)?,
            mls_public_key: SigningPublicKey::from_bytes(&binding.mls_public_key)?,
            signature: Signature::from_bytes(&binding.signature)?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ReservedKeyPackage {
    binding: MlsIdentityBinding,
    intended_consumer: SigningPublicKey,
    tls_bytes: Vec<u8>,
    package_hash: [u8; 32],
    reservation_signature: Signature,
}

impl ReservedKeyPackage {
    /// Issues a KeyPackage for one group, reserved for `intended_consumer`.
    /// Its leaf carries `member_keys`, which must be this identity's keys.
    pub fn issue(
        identity: &impl SecureIdentity,
        intended_consumer: SigningPublicKey,
        member_keys: &GroupMemberKeys,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        Self::issue_with(
            identity,
            intended_consumer,
            member_keys,
            LeafSupport::Devices,
            storage,
        )
    }

    pub(crate) fn issue_with(
        identity: &impl SecureIdentity,
        intended_consumer: SigningPublicKey,
        member_keys: &GroupMemberKeys,
        support: LeafSupport,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        let binding = MlsIdentityBinding::create(identity)?;
        let signer = PlatformMlsSigner::new(identity);
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(leaf_capabilities(support))
            .leaf_node_extensions(
                MlsLeafBinding::new(&binding, member_keys, support.person())?.extensions()?,
            )
            .build(
                CIPHERSUITE,
                storage.provider(),
                &signer,
                binding.credential_with_key(),
            )
            .map_err(|_| signer.refused("issue group KeyPackage"))?;
        let tls_bytes = key_package
            .key_package()
            .tls_serialize_detached()
            .map_err(|_| Error::Serialization)?;
        let package_hash = Sha256::digest(&tls_bytes).into();
        let reservation_signature = identity.sign(
            IdentityPurpose::Root,
            &reservation_message(intended_consumer, package_hash),
        )?;
        Ok(Self {
            binding,
            intended_consumer,
            tls_bytes,
            package_hash,
            reservation_signature,
        })
    }

    pub fn verify_for(&self, consumer: SigningPublicKey) -> Result<(), Error> {
        self.leaf_binding_for(consumer).map(|_| ())
    }

    /// Verifies the reservation, the KeyPackage, and its leaf binding, and
    /// returns the binding. Its member keys are checked by the caller, who
    /// knows the group and its owner.
    pub(crate) fn leaf_binding_for(
        &self,
        consumer: SigningPublicKey,
    ) -> Result<MlsLeafBinding, Error> {
        if consumer != self.intended_consumer {
            return Err(Error::InvalidSignature);
        }
        self.binding.verify()?;
        if <[u8; 32]>::from(Sha256::digest(&self.tls_bytes)) != self.package_hash {
            return Err(Error::InvalidSignature);
        }
        self.binding.root_public_key.verify(
            &reservation_message(self.intended_consumer, self.package_hash),
            &self.reservation_signature,
        )?;
        let key_package = self.validated_key_package()?;
        let leaf = key_package.leaf_node();
        let leaf_binding = MlsLeafBinding::from_leaf(leaf)?;
        if leaf_binding.root_public_key() != self.binding.root_public_key
            || leaf.signature_key().as_slice() != self.binding.mls_public_key.as_slice()
        {
            return Err(Error::InvalidSignature);
        }
        Ok(leaf_binding)
    }

    pub fn tls_bytes(&self) -> &[u8] {
        &self.tls_bytes
    }

    pub(crate) fn issuer(&self) -> SigningPublicKey {
        self.binding.root_public_key
    }

    pub(crate) fn package_hash(&self) -> [u8; 32] {
        self.package_hash
    }

    pub(crate) fn validated_key_package(&self) -> Result<KeyPackage, Error> {
        let package = KeyPackageIn::tls_deserialize_exact(&self.tls_bytes)
            .map_err(|_| Error::MalformedBundle)?;
        let provider = openmls_rust_crypto::OpenMlsRustCrypto::default();
        let package = package
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .map_err(|_| Error::InvalidSignature)?;
        require_ciphersuite(package.ciphersuite())?;
        Ok(package)
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::ReservedKeyPackage {
            binding: Some(self.binding.to_proto()),
            intended_consumer: self.intended_consumer.to_vec(),
            key_package: self.tls_bytes.clone(),
            package_hash: self.package_hash.to_vec(),
            reservation_signature: self.reservation_signature.to_vec(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let package: proto::ReservedKeyPackage = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("reserved KeyPackage bytes"),
            Error::MalformedBundle,
        )?;
        Ok(Self {
            binding: MlsIdentityBinding::from_proto(
                package.binding.ok_or(Error::MalformedBundle)?,
            )?,
            intended_consumer: SigningPublicKey::from_bytes(&package.intended_consumer)?,
            tls_bytes: package.key_package,
            package_hash: fixed(&package.package_hash, Error::InvalidKey)?,
            reservation_signature: Signature::from_bytes(&package.reservation_signature)?,
        })
    }
}

fn binding_message(root: SigningPublicKey, mls: SigningPublicKey) -> Vec<u8> {
    let mut message = BINDING_DOMAIN.to_vec();
    message.extend_from_slice(&BINDING_VERSION.to_be_bytes());
    message.extend_from_slice(&CIPHERSUITE_ID.to_be_bytes());
    message.extend_from_slice(root.as_bytes());
    message.extend_from_slice(mls.as_bytes());
    message
}

fn reservation_message(consumer: SigningPublicKey, package_hash: [u8; 32]) -> Vec<u8> {
    let mut message = RESERVATION_DOMAIN.to_vec();
    message.extend_from_slice(consumer.as_bytes());
    message.extend_from_slice(&package_hash);
    message
}
