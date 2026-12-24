//! End-to-end-encrypted messaging core for Pigeon. Groups and 1:1 chats are
//! both MLS groups on ciphersuite `0x0051` (ML-KEM-768, ML-DSA-65); a 1:1 chat
//! is a group of two.
//!
//! A long-term ML-DSA-65 root key signs each MLS leaf's signature key, and a
//! member is named by [`MemberId`], the SHA-384 digest of that root key.
//! Comparing a [`safety_number`] in person authenticates both root keys, and
//! with them every leaf they signed.
//!
//! Wire types use the `pigeon.wire.v1` protobuf schemas in
//! `crates/pigeon-core/proto/pigeon/wire/v1/`.

#![forbid(unsafe_code)]

mod attachment;
mod client;
mod directory;
mod error;
mod group;
mod identity;
mod message_change;
mod pairwise;
mod storage;
mod wire;

pub use attachment::{
    AEAD_TAG_BYTES, ATTACHMENT_KEY_BYTES, AttachmentOpener, AttachmentPointer, AttachmentSealer,
    BLOB_LOCATOR_BYTES, BlobPutAuthorization, CHUNK_BYTES, MAX_ATTACHMENT_BYTES,
    MAX_ATTACHMENT_CHUNKS, MAX_ATTACHMENT_POINTERS_BYTES, MAX_ATTACHMENTS_PER_MESSAGE,
    MAX_BLOB_BYTES, MAX_FILE_NAME_BYTES, MAX_MEDIA_TYPE_BYTES, MAX_THUMBNAIL_BYTES, blob_locator,
    blob_put_transcript,
};
pub use client::{
    AppEvent, ClientCommand, ClientOutput, ClientSnapshot, GroupMessageOutcome, ItemCopy,
    LinkNotesFrom, OutboundItem, PigeonClient,
};
pub use directory::{
    AccountName, DeviceList, DirectoryError, HeldList, LinkError, ListedDevice, Person, PersonId,
    PinnedDirectory, SignedDeviceList, rewrites_display,
};
pub use error::Error;
pub use group::{
    AcknowledgedMessage, Actor, AuthenticatedGroupMessage, ChainPlace, CoordinatorBinding,
    CoordinatorChain, CoordinatorChainError, CoordinatorReceipt, GroupAction, GroupApplication,
    GroupCiphertext, GroupCreationConfig, GroupEngine, GroupId, GroupMessageId,
    GroupMutationCandidate, GroupRelayCapability, GroupRelayControl, GroupRelayControlKind,
    GroupRelayRegistration, PendingMutation, PigeonGroupPolicy, PolicyError, PolicyEvent,
    PolicyEventKind, RecoveryCertificate, RecoveryEndorsement, RecoveryError, RecoveryProposal,
    coordinator_receipt_transcript, relay_capability_id, validate_transition,
};
pub use identity::{
    BACKUP_PUBLIC_KEY_BYTES, BackupKeypair, CONTACT_CARD_VERSION, ContactCard, GroupInviteInbox,
    GroupInviteIntent, GroupInviteMode, GroupInviteReply, GroupInviteReplyInbox,
    GroupInviteReplyStatus, GroupInviteTicket, GroupJoinMaterial, GroupJoinRequest,
    GroupMemberKeys, IdentityError, IdentityPurpose, MemberId, MlsIdentityBinding,
    ReservedKeyPackage, SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, SIGNING_SEED_BYTES,
    SecureIdentity, Signature, SigningKeypair, SigningPublicKey, mailbox_address,
    mailbox_challenge_transcript, safety_number, seal_to_backup,
};
pub use message_change::{
    DELETE_WINDOW_MS, EDIT_WINDOW_MS, MAX_KEPT_EDIT_VERSIONS, MAX_READ_RECEIPT_IDS, MessageChange,
    MessageChangeRefusal, OriginalMessage, check_message_change,
};
pub use storage::{
    MemoryStateStore, NextCheckpoint, NextPart, SealedCheckpoint, StateStore, StorageError,
    StoredCheckpoint, StoredPart, TransactionalOpenMlsStorage, WholeStateStore,
};
pub use wire::proto as wire_proto;
pub use wire::{
    MAX_CLIENT_CHECKPOINT_BYTES, MAX_CLIENT_COMMAND_BYTES, MAX_DIRECT_MESSAGE_BYTES,
    MAX_DIRECT_RELAY_URLS, MAX_FUTURE_EPOCHS, MAX_GROUP_ACKNOWLEDGEMENT_BATCH,
    MAX_GROUP_APPLICATION_BYTES, MAX_GROUP_INVITE_CIPHERTEXT_BYTES, MAX_GROUP_INVITE_REPLY_BYTES,
    MAX_GROUP_MEMBERS, MAX_LINK_PREVIEW_DESCRIPTION_BYTES, MAX_LINK_PREVIEW_TEXT_BYTES,
    MAX_MLS_OBJECT_BYTES, MAX_PENDING_EFFECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES,
    MAX_PROPOSAL_CANDIDATES, MAX_STABLE_ID_BYTES, PROTOCOL_VERSION, decode_client_command,
};
