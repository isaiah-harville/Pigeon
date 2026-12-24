use core::fmt;

use crate::directory::DirectoryError;
use crate::group::PolicyError;
use crate::identity::IdentityError;
use crate::storage::StorageError;

/// Everything pigeon-core can fail with. Authentication-style failures
/// ([`Error::InvalidSignature`], [`Error::Decryption`]) are deliberately not
/// papered over with retries or fallbacks — a failed binding or AEAD check is a
/// hard stop.
#[derive(Debug)]
pub enum Error {
    /// A key was the wrong length or not a valid encoding, or names no
    /// known contact or group.
    InvalidKey,
    /// A signature or binding did not verify, or an authenticated object was
    /// refused (a replay, the wrong peer, or a state transition not allowed).
    InvalidSignature,
    /// An encoding was the wrong length or otherwise malformed.
    MalformedBundle,
    /// The OS entropy source failed while generating key material.
    Entropy,
    /// This client's own state could not be serialized or decoded. Malformed
    /// input is [`Error::MalformedBundle`].
    Serialization,
    /// State that OpenMLS stored is not JSON. The error says where, and quotes
    /// none of the state.
    StateJson(serde_json::Error),
    /// An input exceeded a named, pre-cryptographic resource limit.
    ResourceLimit(&'static str),
    /// This client already holds as much of the named state as it may, so the
    /// command was refused and nothing was saved. Acknowledging effects always
    /// works; the transport keeps an inbound copy and retries it after that.
    ClientFull(&'static str),
    /// Another change to this group, made on this device, is still waiting for
    /// its coordinator receipt. The same input can succeed once it settles.
    GroupBusy(&'static str),
    /// The group waits for a directory key the host has not pinned, so nothing
    /// is sent to it: whoever is in it may have changed. Its state names the
    /// key (`GroupState.held_commit`).
    GroupHeld,
    /// A versioned cross-language object is not supported by this core.
    UnsupportedVersion { kind: &'static str, version: u32 },
    /// An MLS KeyPackage, Welcome, or group is on a ciphersuite other than
    /// `0x0051`.
    UnsupportedCiphersuite(u16),
    /// Durable checkpoint replacement failed.
    Persistence(StorageError),
    /// The platform secure-identity operation failed.
    Identity(IdentityError),
    /// Authenticated group policy rejected a requested or received transition.
    GroupPolicy(PolicyError),
    /// The host's directory, or what it stated about an account's devices, was
    /// refused.
    Directory(DirectoryError),
    /// OpenMLS rejected an operation. A failure of the platform signer under
    /// it is [`Error::Identity`].
    Mls(&'static str),
    /// A sealed invite payload or chat message did not open: wrong key,
    /// wrong context, a replay, or a tampered ciphertext.
    Decryption,
    /// A contact card from before post-quantum Pigeon (versions 1 to 3). The
    /// contact has to share a new card.
    LegacyContactCard,
}

impl Error {
    /// Whether the same input could succeed later, because this device and not
    /// the input is at fault. A transport keeps its copy of an input refused
    /// this way, and deletes one refused any other way: retrying that would
    /// let its sender fill the mailbox or hold up the entries behind it.
    pub fn may_clear(&self) -> bool {
        match self {
            Error::Entropy
            | Error::Serialization
            | Error::StateJson(_)
            | Error::ClientFull(_)
            | Error::GroupBusy(_)
            | Error::GroupHeld
            | Error::Persistence(_)
            | Error::Identity(_) => true,
            Error::InvalidKey
            | Error::InvalidSignature
            | Error::MalformedBundle
            | Error::ResourceLimit(_)
            | Error::UnsupportedVersion { .. }
            | Error::UnsupportedCiphersuite(_)
            | Error::GroupPolicy(_)
            | Error::Directory(_)
            | Error::Mls(_)
            | Error::Decryption
            | Error::LegacyContactCard => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidKey => write!(f, "invalid key"),
            Error::InvalidSignature => write!(f, "signature did not verify"),
            Error::MalformedBundle => write!(f, "malformed bundle encoding"),
            Error::Entropy => write!(f, "OS entropy source failed"),
            Error::Serialization | Error::StateJson(_) => write!(f, "state serialization failed"),
            Error::ResourceLimit(name) => write!(f, "resource limit exceeded: {name}"),
            Error::ClientFull(name) => write!(
                f,
                "this client holds too many {name}; acknowledge delivered effects, or remove contacts or groups, to make room"
            ),
            Error::GroupBusy(change) => write!(f, "{change} already pending"),
            Error::GroupHeld => f.write_str(
                "this group waits for a directory key that is not pinned; pin the directory's current keys and reopen the client",
            ),
            Error::UnsupportedVersion { kind, version } => {
                write!(f, "unsupported {kind} version {version}")
            }
            Error::UnsupportedCiphersuite(suite) => write!(
                f,
                "MLS ciphersuite 0x{suite:04x} is not supported; Pigeon groups use 0x0051"
            ),
            Error::Persistence(error) => write!(f, "checkpoint persistence failed: {error}"),
            Error::Identity(error) => write!(f, "secure identity failed: {error}"),
            Error::GroupPolicy(error) => write!(f, "{error}"),
            Error::Directory(error) => write!(f, "{error}"),
            Error::Mls(operation) => write!(f, "MLS operation failed: {operation}"),
            Error::Decryption => write!(f, "ciphertext did not authenticate"),
            Error::LegacyContactCard => write!(
                f,
                "this contact card is from an older Pigeon; ask the contact to share their card again"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::StateJson(error) => Some(error),
            Error::Persistence(error) => Some(error),
            Error::Identity(error) => Some(error),
            Error::GroupPolicy(error) => Some(error),
            Error::Directory(error) => Some(error),
            _ => None,
        }
    }
}

impl From<StorageError> for Error {
    fn from(error: StorageError) -> Self {
        Self::Persistence(error)
    }
}

impl From<IdentityError> for Error {
    fn from(error: IdentityError) -> Self {
        Self::Identity(error)
    }
}

impl From<DirectoryError> for Error {
    fn from(error: DirectoryError) -> Self {
        Self::Directory(error)
    }
}

impl From<PolicyError> for Error {
    fn from(error: PolicyError) -> Self {
        Self::GroupPolicy(error)
    }
}
