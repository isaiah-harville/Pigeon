//! Named protocol resource limits. These are checked before expensive crypto.

pub const PROTOCOL_VERSION: u32 = 2;
pub(crate) const PAIRWISE_PAYLOAD_VERSION: u32 = 2;
pub const MAX_DIRECT_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_DIRECT_REACTION_BYTES: usize = 128;
pub const MAX_DIRECT_RELAY_URLS: usize = 8;
pub const MAX_CONTACT_CARD_BYTES: usize = 64 * 1024;
pub(crate) const MAX_GROUP_INVITE_TICKET_BYTES: usize = 8 * 1024;
pub(crate) const MAX_GROUP_INVITE_INTENT_BYTES: usize = 8 * 1024;
pub(crate) const MAX_GROUP_INVITE_CIPHERTEXT_BYTES: usize = 64 * 1024;
pub(crate) const MAX_GROUP_INVITE_REPLY_BYTES: usize = 32 * 1024;
pub const LEGACY_PAIRWISE_MIGRATION_VERSION: u32 = 1;
pub const MAX_INCOMING_MESSAGE_REQUESTS: usize = 50;
pub const IDENTITY_KEY_BYTES: usize = crate::identity::SIGNING_PUBLIC_KEY_BYTES;
pub const GROUP_ID_BYTES: usize = 32;
pub const MAX_CLIENT_COMMAND_BYTES: usize = MAX_MLS_OBJECT_BYTES + 256 * 1024;
pub const MAX_CLIENT_CHECKPOINT_BYTES: usize = 64 * 1024 * 1024;
/// A 128-member group's policy inlines each member's ML-DSA-65 keys and
/// binding signature, so its Welcome and commits reach about 2.4 MB.
pub const MAX_MLS_OBJECT_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_GROUP_APPLICATION_BYTES: usize = 64 * 1024;
/// Encoded group application content, which must still fit one MLS object.
pub(crate) const MAX_GROUP_CONTENT_BYTES: usize = MAX_MLS_OBJECT_BYTES - 64 * 1024;
pub const MAX_GROUP_MEMBERS: usize = 128;
/// Delivery receipts carried by one group acknowledgement application.
pub const MAX_GROUP_ACKNOWLEDGEMENT_BATCH: usize = 128;
pub const MAX_GROUP_NAME_BYTES: usize = 256;
pub const MAX_GROUP_NAME_SCALARS: usize = 64;
pub const MAX_RELAY_URL_BYTES: usize = 2 * 1024;
pub const MAX_POLICY_STRING_BYTES: usize = MAX_RELAY_URL_BYTES;
pub const MAX_STABLE_ID_BYTES: usize = 128;
pub const MAX_FUTURE_EPOCHS: usize = 8;
pub const MAX_PAST_EPOCHS: usize = 8;
pub const MAX_FUTURE_EPOCH_BUFFER_BYTES: usize = 2 * MAX_MLS_OBJECT_BYTES;
pub const MAX_PROPOSAL_CANDIDATES: usize = 256;
pub const MAX_PENDING_OUTBOUND_ENTRIES: usize = 1024;
pub const MAX_PENDING_EFFECT_BYTES: usize = 16 * 1024 * 1024;
