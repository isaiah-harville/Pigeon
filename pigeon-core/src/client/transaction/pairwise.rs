//! Pairwise chats in the client transaction: contacts, the KeyPackage and
//! Welcome that open a chat, and the payloads that travel in it (ADR 0004).

mod applications;
mod contacts;
mod held;
mod inbound;
mod outbound;
mod requests;

pub(super) use applications::remember_pairwise_digest;
pub(super) use contacts::is_blocked;
pub(super) use held::hold_payload;
pub(super) use inbound::{Admission, AppliedPairwise, is_addressed_group_control};
pub(super) use outbound::is_contact;

use prost::Message;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::identity::{IdentityPurpose, MemberId, SecureIdentity};
use crate::storage::TransactionalOpenMlsStorage;
use crate::wire::{PROTOCOL_VERSION, proto};

/// Payloads queued for one contact before the chat exists.
const MAX_QUEUED_PAYLOADS: usize = 256;

fn local_member<I: SecureIdentity>(identity: &I) -> Result<MemberId, Error> {
    Ok(MemberId::of(
        &identity.ensure_public_key(IdentityPurpose::Root)?,
    ))
}

/// Runs `stage` against the candidate's OpenMLS state and writes the state
/// back only if it succeeds.
fn with_mls<T>(
    candidate: &mut proto::ClientCheckpoint,
    stage: impl FnOnce(&TransactionalOpenMlsStorage, &mut proto::ClientCheckpoint) -> Result<T, Error>,
) -> Result<T, Error> {
    let storage = if candidate.openmls_checkpoint.is_empty() {
        TransactionalOpenMlsStorage::new()
    } else {
        TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?
    };
    let value = stage(&storage, candidate)?;
    candidate.openmls_checkpoint = storage.export_checkpoint()?;
    Ok(value)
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
    local_only: bool,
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
        local_only,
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
