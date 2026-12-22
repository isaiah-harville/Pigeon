use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard};

use pigeon_core::{
    ClientCommand, GroupId, IdentityError, IdentityPurpose, PigeonClient, SealedCheckpoint,
    SecureIdentity, Signature, SigningPublicKey, StorageError, WholeStateStore, BLOB_LOCATOR_BYTES,
};

use crate::PigeonError;

#[derive(Clone, Copy, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum IdentityPurposeKind {
    Root,
    Mls,
    Relay,
    GroupCapability,
    GroupRecovery,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct IdentityPurposeRequest {
    pub kind: IdentityPurposeKind,
    /// Exactly 32 bytes for group-scoped purposes; empty otherwise.
    pub group_id: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct Checkpoint {
    pub generation: u64,
    /// Opaque core state. The host must seal these bytes before durable storage.
    pub bytes: Vec<u8>,
    pub sha256: Vec<u8>,
}

/// What `put_group` on `/blob/ws` carries besides the blob: the group's
/// coordination id, the uploader's capability id, and the ML-DSA-65
/// signature over the blob-put transcript.
#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BlobPutAuthorizationView {
    pub coordination_id: Vec<u8>,
    pub capability_id: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Error)]
pub enum PlatformError {
    Unavailable,
    Conflict,
    Corrupt,
    SigningFailed,
    InvalidOutput,
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Unavailable => "platform service unavailable",
            Self::Conflict => "checkpoint generation conflict",
            Self::Corrupt => "checkpoint is corrupt",
            Self::SigningFailed => "platform signing failed",
            Self::InvalidOutput => "platform returned invalid output",
        })
    }
}

impl std::error::Error for PlatformError {}

impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable
    }
}

/// Platform-backed public-key lookup and signing. Private key material never
/// crosses into Rust or out through this interface. Every purpose is ML-DSA-65
/// (1,952-byte key, 3,309-byte signature, empty context); `Mls` is the MLS
/// leaf signature key and must be a different key from `Root`.
#[uniffi::export(with_foreign)]
pub trait PlatformIdentity: Send + Sync + Debug {
    fn ensure_public_key(&self, purpose: IdentityPurposeRequest) -> Result<Vec<u8>, PlatformError>;
    fn sign(
        &self,
        purpose: IdentityPurposeRequest,
        message: Vec<u8>,
    ) -> Result<Vec<u8>, PlatformError>;
}

/// Atomic storage boundary. `replace` must seal and durably replace the
/// checkpoint before returning success.
#[uniffi::export(with_foreign)]
pub trait CheckpointStore: Send + Sync + Debug {
    fn load(&self) -> Result<Option<Checkpoint>, PlatformError>;
    fn replace(&self, expected_generation: u64, next: Checkpoint) -> Result<(), PlatformError>;
}

#[derive(Clone, Debug)]
pub(crate) struct ForeignIdentity {
    pub(crate) platform: Arc<dyn PlatformIdentity>,
}

impl SecureIdentity for ForeignIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        let key = self
            .platform
            .ensure_public_key(purpose_request(purpose))
            .map_err(|_| IdentityError::Unavailable)?;
        SigningPublicKey::from_bytes(&key).map_err(|_| IdentityError::Unavailable)
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        let signature = self
            .platform
            .sign(purpose_request(purpose), message.to_vec())
            .map_err(|_| IdentityError::SigningFailed)?;
        Signature::from_bytes(&signature).map_err(|_| IdentityError::SigningFailed)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ForeignStore {
    pub(crate) platform: Arc<dyn CheckpointStore>,
}

impl WholeStateStore for ForeignStore {
    fn load(&self) -> Result<Option<SealedCheckpoint>, StorageError> {
        self.platform
            .load()
            .map_err(storage_error)?
            .map(checkpoint_from_ffi)
            .transpose()
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: SealedCheckpoint,
    ) -> Result<(), StorageError> {
        self.platform
            .replace(expected_generation, checkpoint_to_ffi(next))
            .map_err(storage_error)
    }
}

/// Transactional, byte-oriented application client. Commands and outputs are
/// versioned protobuf bytes; all cryptographic state stays behind core APIs.
#[derive(uniffi::Object)]
pub struct FfiClient {
    inner: Mutex<PigeonClient<ForeignStore, ForeignIdentity>>,
}

#[uniffi::export]
impl FfiClient {
    #[uniffi::constructor]
    pub fn new(
        identity: Arc<dyn PlatformIdentity>,
        store: Arc<dyn CheckpointStore>,
    ) -> Result<Arc<Self>, PigeonError> {
        let client = PigeonClient::new(
            ForeignStore { platform: store },
            ForeignIdentity { platform: identity },
        )?;
        Ok(Arc::new(Self {
            inner: Mutex::new(client),
        }))
    }

    pub fn execute(&self, command: Vec<u8>) -> Result<Vec<u8>, PigeonError> {
        let command = ClientCommand::decode(&command)?;
        let output = self.client()?.execute(command)?;
        Ok(output.encode())
    }

    pub fn checkpoint_generation(&self) -> Result<u64, PigeonError> {
        Ok(self.client()?.checkpoint_generation())
    }

    /// Returns a versioned, read-only projection of durable group state. This
    /// never advances or replaces the checkpoint.
    pub fn snapshot(&self) -> Result<Vec<u8>, PigeonError> {
        Ok(self.client()?.snapshot()?.encode())
    }

    /// Signs an authenticated group relay challenge without exposing the
    /// capability key or transcript construction to the host platform.
    pub fn sign_group_relay_challenge(
        &self,
        group_id: Vec<u8>,
        nonce: Vec<u8>,
    ) -> Result<Vec<u8>, PigeonError> {
        let group_id =
            GroupId::from_bytes(group_id.try_into().map_err(|_| PigeonError::InvalidKey)?);
        let nonce = nonce.try_into().map_err(|_| PigeonError::InvalidKey)?;
        Ok(self
            .client()?
            .sign_group_relay_challenge(group_id, nonce)?
            .to_vec())
    }

    /// Authorizes storing the blob named `locator` on the group relay for
    /// `readers` members, signed by this member's group capability key inside
    /// the core.
    pub fn sign_group_blob_put(
        &self,
        group_id: Vec<u8>,
        locator: Vec<u8>,
        readers: u32,
    ) -> Result<BlobPutAuthorizationView, PigeonError> {
        let group_id =
            GroupId::from_bytes(group_id.try_into().map_err(|_| PigeonError::InvalidKey)?);
        let locator: [u8; BLOB_LOCATOR_BYTES] =
            locator.try_into().map_err(|_| PigeonError::InvalidKey)?;
        let authorization = self
            .client()?
            .sign_group_blob_put(group_id, locator, readers)?;
        Ok(BlobPutAuthorizationView {
            coordination_id: authorization.coordination_id.to_vec(),
            capability_id: authorization.capability_id.to_vec(),
            signature: authorization.signature.as_bytes().to_vec(),
        })
    }

    /// Signs a nonce with the short-lived invite or reply mailbox key held in
    /// the sealed client checkpoint. The key never crosses the FFI boundary.
    pub fn sign_group_invite_mailbox_challenge(
        &self,
        address: Vec<u8>,
        nonce: Vec<u8>,
    ) -> Result<Vec<u8>, PigeonError> {
        Ok(self
            .client()?
            .sign_group_invite_mailbox_challenge(&address, &nonce)?
            .to_vec())
    }
}

impl FfiClient {
    fn client(
        &self,
    ) -> Result<MutexGuard<'_, PigeonClient<ForeignStore, ForeignIdentity>>, PigeonError> {
        self.inner.lock().map_err(|_| PigeonError::Persistence)
    }
}

fn purpose_request(purpose: IdentityPurpose) -> IdentityPurposeRequest {
    let (kind, group_id) = match purpose {
        IdentityPurpose::Root => (IdentityPurposeKind::Root, Vec::new()),
        IdentityPurpose::Relay => (IdentityPurposeKind::Relay, Vec::new()),
        IdentityPurpose::Mls => (IdentityPurposeKind::Mls, Vec::new()),
        IdentityPurpose::GroupCapability(group_id) => {
            (IdentityPurposeKind::GroupCapability, group_id.to_vec())
        }
        IdentityPurpose::GroupRecovery(group_id) => {
            (IdentityPurposeKind::GroupRecovery, group_id.to_vec())
        }
    };
    IdentityPurposeRequest { kind, group_id }
}

fn checkpoint_from_ffi(checkpoint: Checkpoint) -> Result<SealedCheckpoint, StorageError> {
    Ok(SealedCheckpoint {
        generation: checkpoint.generation,
        bytes: checkpoint.bytes,
        sha256: checkpoint
            .sha256
            .try_into()
            .map_err(|_| StorageError::Corrupt)?,
    })
}

fn checkpoint_to_ffi(checkpoint: SealedCheckpoint) -> Checkpoint {
    Checkpoint {
        generation: checkpoint.generation,
        bytes: checkpoint.bytes,
        sha256: checkpoint.sha256.to_vec(),
    }
}

fn storage_error(error: PlatformError) -> StorageError {
    match error {
        PlatformError::Conflict => StorageError::Conflict,
        PlatformError::Corrupt | PlatformError::InvalidOutput => StorageError::Corrupt,
        PlatformError::Unavailable | PlatformError::SigningFailed => StorageError::Unavailable,
    }
}
