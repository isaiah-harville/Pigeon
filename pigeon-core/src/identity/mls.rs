use openmls::prelude::*;
use openmls_traits::OpenMlsProvider;
use openmls_traits::signatures::{Signer as OpenMlsSigner, SignerError};
use prost::Message;
use sha2::{Digest, Sha256};
use tls_codec::{Deserialize, Serialize};

use super::signing::{SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, Signature, SigningPublicKey};
use super::{IdentityPurpose, SecureIdentity};
use crate::Error;
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{MAX_MLS_OBJECT_BYTES, decode_bounded, fixed, proto};

const BINDING_DOMAIN: &[u8] = b"pigeon.identity.mls.v1";
const RESERVATION_DOMAIN: &[u8] = b"pigeon.mls.key-package.consumer.v1";
const BINDING_VERSION: u32 = 1;
/// The only MLS ciphersuite Pigeon creates, joins, or accepts: `0x0051`,
/// ML-KEM-768, AES-256-GCM, SHA-384, ML-DSA-65 (ADR 0002).
pub(crate) const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65;
const CIPHERSUITE_ID: u16 = CIPHERSUITE as u16;
pub(crate) const POLICY_EXTENSION_TYPE_ID: u16 = 0xf001;

/// Leaf capabilities for every Pigeon KeyPackage and group: suite `0x0051`
/// only, the policy extension, and basic credentials.
pub(crate) fn leaf_capabilities() -> Capabilities {
    Capabilities::builder()
        .ciphersuites(vec![CIPHERSUITE])
        .extensions(vec![ExtensionType::Unknown(POLICY_EXTENSION_TYPE_ID)])
        .credentials(vec![CredentialType::Basic])
        .build()
}

pub(crate) struct PlatformMlsSigner<'a, I: SecureIdentity>(pub(crate) &'a I);

impl<I: SecureIdentity> OpenMlsSigner for PlatformMlsSigner<'_, I> {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        self.0
            .sign(IdentityPurpose::Mls, payload)
            .map(|signature| signature.to_vec())
            .map_err(|_| SignerError::SigningError)
    }

    fn signature_scheme(&self) -> SignatureScheme {
        SignatureScheme::MLDSA65
    }
}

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
        let message = binding_message(root_public_key, mls_public_key);
        let signature = identity.sign(IdentityPurpose::Root, &message)?;
        Ok(Self {
            version: BINDING_VERSION,
            ciphersuite: CIPHERSUITE_ID,
            root_public_key,
            mls_public_key,
            signature,
        })
    }

    pub fn verify(&self) -> Result<(), Error> {
        if self.version != BINDING_VERSION || self.ciphersuite != CIPHERSUITE_ID {
            return Err(Error::UnsupportedVersion {
                kind: "MLS identity binding",
                version: self.version,
            });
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

    pub(crate) fn credential_with_key(&self) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(self.encode()).into(),
            signature_key: self.mls_public_key.to_vec().into(),
        }
    }

    pub(crate) fn decode_credential(bytes: &[u8]) -> Result<Self, Error> {
        const ROOT_START: usize = 4 + 2;
        const MLS_START: usize = ROOT_START + SIGNING_PUBLIC_KEY_BYTES;
        const SIGNATURE_START: usize = MLS_START + SIGNING_PUBLIC_KEY_BYTES;
        const ENCODED_BYTES: usize = SIGNATURE_START + SIGNATURE_BYTES;
        if bytes.len() != ENCODED_BYTES {
            return Err(Error::InvalidKey);
        }
        let version = u32::from_be_bytes(bytes[0..4].try_into().map_err(|_| Error::InvalidKey)?);
        let ciphersuite =
            u16::from_be_bytes(bytes[4..6].try_into().map_err(|_| Error::InvalidKey)?);
        let binding = Self {
            version,
            ciphersuite,
            root_public_key: SigningPublicKey::from_bytes(&bytes[ROOT_START..MLS_START])?,
            mls_public_key: SigningPublicKey::from_bytes(&bytes[MLS_START..SIGNATURE_START])?,
            signature: Signature::from_bytes(&bytes[SIGNATURE_START..])?,
        };
        binding.verify()?;
        Ok(binding)
    }

    fn encode(&self) -> Vec<u8> {
        let mut output = Vec::with_capacity(4 + 2 + 2 * SIGNING_PUBLIC_KEY_BYTES + SIGNATURE_BYTES);
        output.extend_from_slice(&self.version.to_be_bytes());
        output.extend_from_slice(&self.ciphersuite.to_be_bytes());
        output.extend_from_slice(self.root_public_key.as_bytes());
        output.extend_from_slice(self.mls_public_key.as_bytes());
        output.extend_from_slice(self.signature.as_bytes());
        output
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
    pub fn issue(
        identity: &impl SecureIdentity,
        intended_consumer: SigningPublicKey,
        storage: &mut TransactionalOpenMlsStorage,
    ) -> Result<Self, Error> {
        let binding = MlsIdentityBinding::create(identity)?;
        let signer = PlatformMlsSigner(identity);
        let credential = binding.credential_with_key();
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(leaf_capabilities())
            .build(CIPHERSUITE, storage.provider(), &signer, credential)
            .map_err(|_| Error::InvalidKey)?;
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

        let key_package = KeyPackageIn::tls_deserialize_exact(&self.tls_bytes)
            .map_err(|_| Error::Serialization)?;
        let credential = key_package.unverified_credential();
        if credential.credential.serialized_content() != self.binding.encode()
            || credential.signature_key.as_slice() != self.binding.mls_public_key.as_slice()
        {
            return Err(Error::InvalidSignature);
        }
        let provider = openmls_rust_crypto::OpenMlsRustCrypto::default();
        let validated = key_package
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .map_err(|_| Error::InvalidSignature)?;
        if validated.ciphersuite() != CIPHERSUITE {
            return Err(Error::InvalidKey);
        }
        Ok(())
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
            .map_err(|_| Error::Serialization)?;
        let provider = openmls_rust_crypto::OpenMlsRustCrypto::default();
        package
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .map_err(|_| Error::InvalidSignature)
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
            Error::Serialization,
        )?;
        Ok(Self {
            binding: MlsIdentityBinding::from_proto(package.binding.ok_or(Error::Serialization)?)?,
            intended_consumer: SigningPublicKey::from_bytes(&package.intended_consumer)?,
            tls_bytes: package.key_package,
            package_hash: fixed(&package.package_hash, Error::InvalidKey)?,
            reservation_signature: Signature::from_bytes(&package.reservation_signature)?,
        })
    }
}

#[derive(Clone, Default)]
pub struct KeyPackagePool {
    entries: Vec<(ReservedKeyPackage, bool)>,
}

impl KeyPackagePool {
    pub fn insert_for(
        &mut self,
        local_consumer: SigningPublicKey,
        package: ReservedKeyPackage,
    ) -> Result<(), Error> {
        package.verify_for(local_consumer)?;
        if self
            .entries
            .iter()
            .any(|(existing, _)| existing.package_hash == package.package_hash)
        {
            return Err(Error::InvalidSignature);
        }
        self.entries.push((package, false));
        Ok(())
    }

    pub fn consume(
        &mut self,
        issuer: SigningPublicKey,
        consumer: SigningPublicKey,
    ) -> Result<ReservedKeyPackage, Error> {
        let (package, consumed) = self
            .entries
            .iter_mut()
            .find(|(package, consumed)| {
                !*consumed
                    && package.binding.root_public_key == issuer
                    && package.intended_consumer == consumer
            })
            .ok_or(Error::InvalidKey)?;
        package.verify_for(consumer)?;
        *consumed = true;
        Ok(package.clone())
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
