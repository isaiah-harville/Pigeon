//! End-to-end-encrypted messaging core for Pigeon. Pairwise sessions use Olm
//! through the audited [`vodozemac`] crate; groups use MLS.
//!
//! A long-term Ed25519 identity key signs Olm's Curve25519 identity key
//! ([`IdentityBundle`]) and every published prekey ([`PrekeyBundle`]), so
//! verifying a peer's safety number authenticates the whole channel. The
//! Ed25519 identity is separate from the Olm account, so rotating Olm keys
//! never changes a safety number.
//!
//! Wire types use the `pigeon.wire.v1` protobuf schemas in
//! `proto/pigeon/wire/v1/`.

#![forbid(unsafe_code)]

mod client;
mod error;
mod group;
mod identity;
mod storage;
mod wire;

pub use client::{
    AppEvent, ClientCommand, ClientOutput, ClientSnapshot, GroupMessageOutcome, OutboundItem,
    PigeonClient,
};
pub use error::Error;
pub use group::{
    AcknowledgedMessage, Actor, AuthenticatedGroupMessage, BufferDisposition, CanonicalCandidate,
    CoordinatorBinding, CoordinatorChain, CoordinatorChainError, CoordinatorReceipt,
    DeliveryLedger, EpochBuffer, GroupAction, GroupApplication, GroupCiphertext,
    GroupCreationConfig, GroupDeliveryState, GroupEngine, GroupId, GroupMessageId,
    GroupMutationCandidate, GroupRelayCapability, GroupRelayControl, GroupRelayControlKind,
    GroupRelayRegistration, PendingMutation, PigeonGroupPolicy, PolicyError, PolicyEvent,
    PolicyEventKind, RecoveryCertificate, RecoveryEndorsement, RecoveryError, RecoveryProposal,
    coordinator_receipt_transcript, relay_capability_id, select_canonical_candidate,
    validate_transition,
};
pub use identity::{
    Account, GroupInviteInbox, GroupInviteIntent, GroupInviteMode, GroupInviteReply,
    GroupInviteReplyInbox, GroupInviteReplyStatus, GroupInviteTicket, GroupJoinMaterial,
    GroupJoinRequest, GroupMemberKeys, IdentityBundle, IdentityError, IdentityKeypair,
    IdentityPurpose, Initiation, KeyPackagePool, MlsIdentityBinding, PrekeyBundle,
    ReservedKeyPackage, SecureIdentity, Session, decode_olm_message, encode_olm_message,
};
pub use storage::{
    MemoryStateStore, SealedCheckpoint, StateStore, StorageError, TransactionalOpenMlsStorage,
};
pub use wire::proto as wire_proto;
pub use wire::{
    MAX_CLIENT_COMMAND_BYTES, MAX_DIRECT_MESSAGE_BYTES, MAX_FUTURE_EPOCH_BUFFER_BYTES,
    MAX_FUTURE_EPOCHS, MAX_GROUP_ACKNOWLEDGEMENT_BATCH, MAX_GROUP_APPLICATION_BYTES,
    MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES, MAX_PENDING_OUTBOUND_ENTRIES, MAX_PROPOSAL_CANDIDATES,
    decode_client_command,
};

pub use vodozemac::olm::OlmMessage;
