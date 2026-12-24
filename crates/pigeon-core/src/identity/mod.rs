//! Pigeon's cryptographic identity boundary.
//!
//! Root identity and every protocol derived from it live here: the MLS leaf
//! binding, contact cards, safety numbers, and group invites.

mod backup;
mod boundary;
mod contact;
mod group;
mod mls;
mod mls_leaf;
mod signing;

pub use backup::{BACKUP_PUBLIC_KEY_BYTES, BackupKeypair, seal_to_backup};
pub use boundary::{IdentityError, IdentityPurpose, SecureIdentity};
pub use contact::{
    CONTACT_CARD_VERSION, ContactCard, mailbox_address, mailbox_challenge_transcript, safety_number,
};
pub(crate) use contact::{is_relay_url, is_tls_relay_url};
pub use group::{
    GroupInviteInbox, GroupInviteIntent, GroupInviteMode, GroupInviteReply, GroupInviteReplyInbox,
    GroupInviteReplyStatus, GroupInviteTicket, GroupJoinMaterial, GroupJoinRequest, GroupMemberKeys,
};
pub(crate) use mls::{
    CIPHERSUITE, LINKED_POLICY_EXTENSION_TYPE_ID, LeafSupport, ORDER_START_EXTENSION_TYPE_ID,
    PERSONS_POLICY_EXTENSION_TYPE_ID, POLICY_EXTENSION_TYPE_ID, POLICY_EXTENSION_TYPE_IDS,
    PlatformMlsSigner, leaf_capabilities, pigeon_extension_types, require_ciphersuite,
};
pub use mls::{MlsIdentityBinding, ReservedKeyPackage};
pub use mls_leaf::MemberId;
pub(crate) use mls_leaf::MlsLeafBinding;
pub use signing::{
    SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, SIGNING_SEED_BYTES, Signature, SigningKeypair,
    SigningPublicKey,
};
