// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::Error as CoreError;
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};
use sha2::{Digest, Sha256};

use super::Disposition;

/// A relay frame addressed to this device's mailbox, ready for the core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundPairwise {
    /// The session envelope's payload: the core's pairwise ciphertext.
    pub payload: Vec<u8>,
    /// Keyed by the envelope, not the mesh packet id, so a re-deposit of the
    /// same ciphertext under a fresh packet id is still one command.
    pub request_id: String,
}

/// Unwraps a relay frame (a mesh packet around a session envelope). A frame
/// that does not decode, is not a 1:1 envelope, or is for another mailbox
/// gives the same answer on every redelivery, so it is consumed.
pub fn inbound(frame: &[u8], mailbox: &[u8; 32]) -> Result<InboundPairwise, Disposition> {
    let packet = MeshPacket::decode(frame).map_err(|_| Disposition::Consumed)?;
    let envelope = SessionEnvelope::decode(&packet.payload).map_err(|_| Disposition::Consumed)?;
    if envelope.kind != EnvelopeType::Pairwise || envelope.recipient != mailbox {
        return Err(Disposition::Consumed);
    }
    Ok(InboundPairwise {
        request_id: format!("pairwise-{}", hex::encode(Sha256::digest(&packet.payload))),
        payload: envelope.payload,
    })
}

/// Decides whether a 1:1 frame the core refused may be deleted from the relay.
///
/// A failure about the message itself gives the same answer on every
/// redelivery, so the copy is consumed; retrying would let anyone holding our
/// public key fill the mailbox. A failure of this device may clear, so the
/// copy stays. Mirrors the app's `TransportMessageDisposition(pairwiseFailure:)`.
pub fn failure_disposition(error: &CoreError) -> Disposition {
    match error {
        CoreError::InvalidKey
        | CoreError::InvalidSignature
        | CoreError::MalformedBundle
        | CoreError::Decryption
        | CoreError::LegacyContactCard
        | CoreError::ResourceLimit(_)
        | CoreError::UnsupportedVersion { .. }
        | CoreError::UnsupportedCiphersuite(_) => Disposition::Consumed,
        CoreError::FutureEpochBufferFull
        | CoreError::Entropy
        | CoreError::Serialization
        | CoreError::Persistence(_)
        | CoreError::Identity(_)
        | CoreError::GroupPolicy(_)
        | CoreError::Mls(_) => Disposition::Retry,
    }
}
