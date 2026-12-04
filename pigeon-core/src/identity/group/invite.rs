use vodozemac::olm::Account as OlmAccount;

use super::material::GroupJoinMaterial;
use crate::group::GroupId;
use crate::identity::{Signature, SigningKeypair, SigningPublicKey};
use crate::wire::{
    MAX_GROUP_INVITE_CIPHERTEXT_BYTES as MAX_CIPHERTEXT_BYTES,
    MAX_GROUP_INVITE_INTENT_BYTES as MAX_INTENT_BYTES,
    MAX_GROUP_INVITE_TICKET_BYTES as MAX_TICKET_BYTES,
};

const TICKET_VERSION: u32 = 1;
const INTENT_VERSION: u32 = 1;
const INTENT_DOMAIN: &[u8] = b"pigeon.identity.group-invite-intent.v1";
const MAX_INBOX_STATE_BYTES: usize = 256 * 1024;
const MAX_CONSUMED_REQUESTS: usize = 1024;

mod inbox;
mod intent;
mod ticket;

/// A short-lived Olm inbox. Its exported state contains private keys and must
/// only be stored inside the presence-gated, transactional client checkpoint.
pub struct GroupInviteInbox {
    olm: OlmAccount,
    mailbox_signing_key: SigningKeypair,
    ticket_digest: [u8; 32],
    consumed_request_ids: Vec<[u8; 32]>,
}

#[derive(Clone, Debug)]
pub struct GroupInviteMaterial {
    request_id: [u8; 32],
    material: GroupJoinMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupInviteMode {
    Public,
    Private,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInviteTicket {
    group_id: GroupId,
    coordination_id: [u8; 32],
    coordinator_public_key: SigningPublicKey,
    relay_url: String,
    inbox_address: SigningPublicKey,
    inbox_curve_identity_key: [u8; 32],
    inbox_fallback_prekey: [u8; 32],
    bearer_secret: [u8; 32],
    expires_at_ms: i64,
    mode: GroupInviteMode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInviteIntent {
    ticket_digest: [u8; 32],
    requester_identity: SigningPublicKey,
    request_id: [u8; 32],
    reply_address: SigningPublicKey,
    reply_curve_identity_key: [u8; 32],
    reply_prekey: [u8; 32],
    signature: Signature,
}
