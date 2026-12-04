//! Pigeon's cryptographic identity boundary.
//!
//! Root identity and every protocol derived from it live here. Pairwise Olm
//! details remain private so bindings and applications can only use the stable,
//! identity-aware core API.

mod boundary;
mod group;
mod mls;
mod mls_leaf;
mod pairwise;
mod root;
mod signing;
#[cfg(test)]
pub(crate) mod test_identity;

pub use boundary::{IdentityError, IdentityPurpose, SecureIdentity};
pub use group::{
    GroupInviteInbox, GroupInviteIntent, GroupInviteMode, GroupInviteReply, GroupInviteReplyInbox,
    GroupInviteReplyStatus, GroupInviteTicket, GroupJoinMaterial, GroupJoinRequest,
    GroupMemberKeys,
};
pub(crate) use mls::{
    CIPHERSUITE, POLICY_EXTENSION_TYPE_ID, PlatformMlsSigner, leaf_capabilities,
    pigeon_extension_types, require_ciphersuite,
};
pub use mls::{KeyPackagePool, MlsIdentityBinding, ReservedKeyPackage};
pub(crate) use mls_leaf::MemberId;
pub(crate) use mls_leaf::MlsLeafBinding;
pub use pairwise::{
    Account, Initiation, PrekeyBundle, Session, decode_olm_message, encode_olm_message,
};
pub(crate) use pairwise::{PlatformAccount, PlatformSession};
pub use root::{IdentityBundle, IdentityKeypair};
pub use signing::{
    SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, SIGNING_SEED_BYTES, Signature, SigningKeypair,
    SigningPublicKey,
};
