//! Pairwise chats in the client transaction: contacts, the KeyPackage and
//! Welcome that open a chat, and the payloads that travel in it (ADR 0004).

mod applications;
mod contacts;
mod held;
mod inbound;
mod outbound;
mod payload;
mod requests;

pub(super) use applications::remember_pairwise_digest;
pub(super) use contacts::{is_blocked, retire_contact, take_retired_floor};
pub(super) use held::hold_payload;
pub(super) use inbound::{Admission, AppliedPairwise, is_addressed_group_control};
pub(super) use outbound::{
    MAX_PENDING_BYTES_PER_CONTACT, MAX_PENDING_PER_CONTACT, is_contact, pending_for,
};
pub(super) use payload::{direct_application_payload, is_receipt, is_written_by_user};

use prost::Message;
use sha2::{Digest, Sha256};

use super::checkpoint::{open_mls, save_mls};
use crate::Error;
use crate::identity::{IdentityPurpose, MemberId, SecureIdentity};
use crate::storage::{MlsScope, TransactionalOpenMlsStorage};
use crate::wire::{PROTOCOL_VERSION, proto};

/// Payloads queued for one contact before the chat exists.
const MAX_QUEUED_PAYLOADS: usize = 256;

fn local_member<I: SecureIdentity>(identity: &I) -> Result<MemberId, Error> {
    Ok(MemberId::of(
        &identity.ensure_public_key(IdentityPurpose::Root)?,
    ))
}

/// Runs `stage` against the MLS state in `scope` and writes the state back only
/// if it succeeds.
fn with_mls<T>(
    candidate: &mut proto::ClientCheckpoint,
    scope: MlsScope,
    stage: impl FnOnce(&TransactionalOpenMlsStorage, &mut proto::ClientCheckpoint) -> Result<T, Error>,
) -> Result<T, Error> {
    let storage = open_mls(candidate, scope)?;
    let value = stage(&storage, candidate)?;
    save_mls(candidate, &storage)?;
    Ok(value)
}

/// The contact's chat, if it exists.
fn chat_of(contact: &proto::StoredPairwiseContact) -> MlsScope {
    MlsScope::groups((!contact.group_id.is_empty()).then_some(contact.group_id.as_slice()))
}

fn contact_index(candidate: &proto::ClientCheckpoint, member: &MemberId) -> Option<usize> {
    candidate
        .pairwise_contacts
        .iter()
        .position(|contact| contact.member_id.as_slice() == member.as_bytes())
}

fn envelope_item(
    item_id: String,
    contact: &proto::StoredPairwiseContact,
    body: proto::pairwise_envelope::Body,
) -> proto::OutboundItem {
    proto::OutboundItem {
        item_id,
        kind: proto::OutboundKind::Pairwise as i32,
        relay_url: contact.relay_url.clone(),
        destination: contact.mailbox_address.clone(),
        payload: proto::PairwiseEnvelope {
            version: PROTOCOL_VERSION,
            body: Some(body),
        }
        .encode_to_vec(),
        ..Default::default()
    }
}

/// A stable outbound id for a chat-opening object.
pub(super) fn derived_item_id(label: &str, bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut id = String::with_capacity(label.len() + 33);
    id.push_str(label);
    id.push(':');
    for byte in &digest[..16] {
        id.push_str(&format!("{byte:02x}"));
    }
    id
}

pub(super) fn pairwise_relationship(
    contact: &proto::StoredPairwiseContact,
) -> Result<proto::PairwiseRelationship, Error> {
    match proto::PairwiseRelationship::try_from(contact.relationship)
        .map_err(|_| Error::Serialization)?
    {
        proto::PairwiseRelationship::Unspecified => Err(Error::Serialization),
        relationship => Ok(relationship),
    }
}
