//! UniFFI surface for `pigeon-core` — the seam the Swift app calls across.
//!
//! Protocol behavior crosses through the transactional [`FfiClient`] as opaque
//! command/output bytes. Identity keys and MLS state, for groups and 1:1 chats
//! alike, remain inside `pigeon-core`, which stays free of UniFFI coupling.

use pigeon_core::{GroupInviteMode, GroupInviteTicket};

uniffi::setup_scaffolding!();

mod client;
pub use client::{
    Checkpoint, CheckpointStore, FfiClient, IdentityPurposeKind, IdentityPurposeRequest,
    PlatformError, PlatformIdentity,
};

/// The attachment limits a host sizes its content with.
mod attachment;
pub use attachment::{AttachmentLimits, attachment_limits};

/// Contact cards, member ids, mailbox addresses, and safety numbers.
mod contact;
pub use contact::{
    ContactCardView, encode_contact_card, mailbox_address, member_id, parse_contact_card,
    safety_number,
};

/// Who may edit or delete a message, and until when.
mod message_change;
pub use message_change::{
    MessageChangeKind, MessageChangeLimits, MessageChangeVerdict, OriginalMessageView,
    check_message_change, message_change_limits,
};

/// Whether a frame or a command the core refused is worth another try.
mod route;

/// The embeddable messaging SDK over `pigeon-client`.
#[cfg(feature = "sdk")]
pub mod sdk;

/// Everything the FFI can fail with. Mirrors [`pigeon_core::Error`] plus the
/// serialization and persistence boundaries owned by this crate.
#[derive(Debug, uniffi::Error)]
pub enum PigeonError {
    InvalidKey,
    InvalidSignature,
    MalformedBundle,
    Entropy,
    Decryption,
    Serialization,
    ResourceLimit,
    /// This client holds as much as it may. Acknowledging effects always works
    /// and makes room, so a refused frame is retried.
    ClientFull,
    /// The group waits for something: another change made on this device is not
    /// ordered yet, or a commit names a directory key the app has not pinned.
    /// The frame is retried.
    GroupBusy,
    UnsupportedVersion,
    Persistence,
    Identity,
    GroupPolicy,
    Mls,
    /// A contact card from before post-quantum Pigeon. Ask the contact to
    /// share their card again.
    LegacyContactCard,
}

impl std::fmt::Display for PigeonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            PigeonError::InvalidKey => "invalid key",
            PigeonError::InvalidSignature => "signature did not verify",
            PigeonError::MalformedBundle => "malformed bundle or message encoding",
            PigeonError::Entropy => "OS entropy source failed",
            PigeonError::Decryption => "ciphertext did not authenticate",
            PigeonError::Serialization => "state serialization failed",
            PigeonError::ResourceLimit => "resource limit exceeded",
            PigeonError::ClientFull => "this client holds too much; acknowledge delivered effects",
            PigeonError::GroupBusy => "this group is waiting for an earlier change",
            PigeonError::UnsupportedVersion => "unsupported protocol version",
            PigeonError::Persistence => "checkpoint persistence failed",
            PigeonError::Identity => "secure identity operation failed",
            PigeonError::GroupPolicy => "group policy rejected the transition",
            PigeonError::Mls => "MLS operation failed",
            PigeonError::LegacyContactCard => {
                "this contact card is from an older Pigeon; ask the contact to share their card again"
            }
        };
        f.write_str(message)
    }
}

impl std::error::Error for PigeonError {}

impl From<pigeon_core::Error> for PigeonError {
    fn from(error: pigeon_core::Error) -> Self {
        use pigeon_core::Error as CoreError;
        match error {
            CoreError::InvalidKey => PigeonError::InvalidKey,
            CoreError::InvalidSignature | CoreError::Directory(_) => PigeonError::InvalidSignature,
            CoreError::MalformedBundle => PigeonError::MalformedBundle,
            CoreError::Entropy => PigeonError::Entropy,
            CoreError::Decryption => PigeonError::Decryption,
            CoreError::Serialization | CoreError::StateJson(_) => PigeonError::Serialization,
            CoreError::ResourceLimit(_) => PigeonError::ResourceLimit,
            CoreError::ClientFull(_) => PigeonError::ClientFull,
            CoreError::GroupBusy(_) | CoreError::GroupHeld => PigeonError::GroupBusy,
            CoreError::UnsupportedVersion { .. } | CoreError::UnsupportedCiphersuite(_) => {
                PigeonError::UnsupportedVersion
            }
            CoreError::Persistence(_) => PigeonError::Persistence,
            CoreError::Identity(_) => PigeonError::Identity,
            CoreError::GroupPolicy(_) => PigeonError::GroupPolicy,
            CoreError::Mls(_) => PigeonError::Mls,
            CoreError::LegacyContactCard => PigeonError::LegacyContactCard,
        }
    }
}

/// Public, validated fields of a shareable invite. The bearer secret remains
/// in the original ticket bytes; callers must keep those bytes in a URL fragment.
#[derive(uniffi::Record)]
pub struct GroupInviteTicketView {
    pub group_id: Vec<u8>,
    pub coordination_id: Vec<u8>,
    pub coordinator_public_key: Vec<u8>,
    pub relay_url: String,
    pub inbox_address: Vec<u8>,
    pub public_mode: bool,
    pub expires_at_ms: i64,
}

#[uniffi::export]
pub fn parse_group_invite_ticket(
    encoded: Vec<u8>,
    now_ms: i64,
) -> Result<GroupInviteTicketView, PigeonError> {
    let ticket = GroupInviteTicket::decode(&encoded)?;
    ticket.validate(now_ms)?;
    Ok(GroupInviteTicketView {
        group_id: ticket.group_id().as_bytes().to_vec(),
        coordination_id: ticket.coordination_id().to_vec(),
        coordinator_public_key: ticket.coordinator_public_key().to_vec(),
        relay_url: ticket.relay_url().to_owned(),
        inbox_address: ticket.inbox_address().to_vec(),
        public_mode: ticket.mode() == GroupInviteMode::Public,
        expires_at_ms: ticket.expires_at_ms(),
    })
}

#[cfg(test)]
mod invite_ticket_tests {
    use super::*;
    use pigeon_core::{GroupId, GroupInviteTicket, SigningKeypair};

    #[test]
    fn ffi_parser_exposes_only_valid_public_fields() {
        let inbox = SigningKeypair::from_seed(&[4; 32]).public_key();
        let ticket = GroupInviteTicket::new(
            GroupId::from_bytes([1; 32]),
            [2; 32],
            SigningKeypair::from_seed(&[3; 32]).public_key(),
            "wss://relay.example/group".to_owned(),
            inbox,
            vec![5; 1184],
            GroupInviteMode::Private,
            1_800_000_000_000,
        )
        .unwrap();
        let encoded = ticket.encode();
        let parsed = parse_group_invite_ticket(encoded.clone(), 1_700_000_000_000).unwrap();
        assert_eq!(parsed.group_id, vec![1; 32]);
        assert_eq!(parsed.inbox_address, inbox.to_vec());
        assert!(!parsed.public_mode);
        assert!(parse_group_invite_ticket(encoded, 1_800_000_000_000).is_err());
    }
}
