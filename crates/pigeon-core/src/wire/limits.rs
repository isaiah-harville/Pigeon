//! Named protocol resource limits. These are checked before expensive crypto.

pub const PROTOCOL_VERSION: u32 = 2;
/// The sealed client checkpoint format. Version 3 holds 1:1 chats as MLS
/// groups; a version 2 checkpoint held Olm state and is refused.
pub const CHECKPOINT_VERSION: u32 = 3;
pub(crate) const PAIRWISE_PAYLOAD_VERSION: u32 = 3;
pub const MAX_DIRECT_MESSAGE_BYTES: usize = 64 * 1024;
/// A reaction in a 1:1 or group chat.
pub const MAX_REACTION_BYTES: usize = 128;
pub const MAX_DIRECT_RELAY_URLS: usize = 8;
/// Bounds on a sender-built link preview (ADR 0013).
pub const MAX_LINK_PREVIEW_URL_BYTES: usize = 2 * 1024;
pub const MAX_LINK_PREVIEW_TEXT_BYTES: usize = 512;
pub const MAX_LINK_PREVIEW_DESCRIPTION_BYTES: usize = 1024;
/// A contact card must fit a level-M QR code with room to spare.
pub const MAX_CONTACT_CARD_BYTES: usize = 600;
pub const MEMBER_ID_BYTES: usize = 48;
/// What linked devices say of their person. It must fit one relay entry.
pub(crate) const MAX_LINKED_DEVICES_BYTES: usize = 184 * 1024;
pub const MAILBOX_ADDRESS_BYTES: usize = 32;
pub(crate) const MAX_GROUP_INVITE_TICKET_BYTES: usize = 8 * 1024;
pub(crate) const MAX_GROUP_INVITE_INTENT_BYTES: usize = 16 * 1024;
pub const MAX_GROUP_INVITE_CIPHERTEXT_BYTES: usize = 64 * 1024;
pub const MAX_GROUP_INVITE_REPLY_BYTES: usize = 32 * 1024;
pub const MAX_INCOMING_MESSAGE_REQUESTS: usize = 50;
pub const MAX_BLOCKED_PAIRWISE_MEMBERS: usize = 1024;
pub const IDENTITY_KEY_BYTES: usize = crate::identity::SIGNING_PUBLIC_KEY_BYTES;
pub const GROUP_ID_BYTES: usize = 32;
pub const MAX_CLIENT_COMMAND_BYTES: usize = MAX_MLS_OBJECT_BYTES + 256 * 1024;
/// The checkpoint size past which a command that adds state is refused.
pub const MAX_CLIENT_CHECKPOINT_BYTES: usize = 64 * 1024 * 1024;
/// The largest checkpoint a launch decodes, which bounds the memory it takes.
/// The room above [`MAX_CLIENT_CHECKPOINT_BYTES`] lets a client that is already
/// past that size open, and run the commands that shrink it.
pub(crate) const MAX_LOADED_CHECKPOINT_BYTES: usize = 4 * MAX_CLIENT_CHECKPOINT_BYTES;
/// The largest MLS object is the Welcome into a 128-member group on suite
/// `0x0051`, measured at 2,601,893 bytes: its ratchet tree carries about
/// 20 KB per leaf (ML-KEM-768 and ML-DSA-65 keys, the leaf signature, and the
/// root binding and group keys). This limit leaves 1.6x headroom. A
/// 128-member policy commit is about 186 KB.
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
/// Messages one group may hold for epochs it has not reached. Their senders are
/// unknown until then, so each group has its own limit and a message past it is
/// passed over: one member can cost its own group early messages, never
/// another group, and never the rest of the relay log.
pub(crate) const MAX_FUTURE_EPOCH_MESSAGES: usize = 64;
pub(crate) const MAX_FUTURE_EPOCH_BUFFER_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PROPOSAL_CANDIDATES: usize = 256;
pub const MAX_PENDING_OUTBOUND_ENTRIES: usize = 1024;
/// Bounds the effects the host has not acknowledged. A commit that adds
/// members keeps its one Welcome once and queues a copy per member, each in
/// that member's chat, as acknowledgements free this budget. A batch is
/// sized so its commit and one Welcome copy fit what is free.
pub const MAX_PENDING_EFFECT_BYTES: usize = 16 * 1024 * 1024;
/// Bounds the effects held for people whose message request is unanswered,
/// apart from [`MAX_PENDING_EFFECT_BYTES`]. All
/// [`MAX_INCOMING_MESSAGE_REQUESTS`] need about 1.5 MB of Welcomes, plus their
/// introductions.
pub(crate) const MAX_REQUEST_EFFECT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_REQUEST_EFFECT_ENTRIES: usize = 128;
