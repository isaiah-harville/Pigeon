// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{Error as CoreError, IdentityError, PolicyError, StorageError};
use pigeon_mesh::{EnvelopeType, MeshPacket, SessionEnvelope};
use sha2::{Digest, Sha256};

use super::*;

const ME: [u8; 32] = [0xAA; 32];

fn frame(kind: EnvelopeType, recipient: [u8; 32], packet_id: Vec<u8>) -> (Vec<u8>, Vec<u8>) {
    let envelope = SessionEnvelope::anonymous(kind, recipient.to_vec(), vec![1, 2, 3]).encode();
    let packet = MeshPacket::new(packet_id, 1, envelope.clone()).encode();
    (packet, envelope)
}

#[test]
fn a_frame_for_this_mailbox_goes_to_the_core_keyed_by_its_envelope() {
    let (packet, envelope) = frame(EnvelopeType::Pairwise, ME, MeshPacket::random_id());
    assert_eq!(
        inbound(&packet, &ME),
        Ok(InboundPairwise {
            payload: vec![1, 2, 3],
            request_id: format!("pairwise-{}", hex::encode(Sha256::digest(&envelope))),
        })
    );
}

#[test]
fn a_redeposit_under_a_new_packet_id_is_the_same_request() {
    let (first, _) = frame(EnvelopeType::Pairwise, ME, MeshPacket::random_id());
    let (second, _) = frame(EnvelopeType::Pairwise, ME, MeshPacket::random_id());
    assert_ne!(first, second);
    assert_eq!(
        inbound(&first, &ME).unwrap().request_id,
        inbound(&second, &ME).unwrap().request_id
    );
}

#[test]
fn frames_that_can_never_apply_are_consumed() {
    let (group, _) = frame(EnvelopeType::GroupMls, ME, MeshPacket::random_id());
    let (elsewhere, _) = frame(EnvelopeType::Pairwise, [0xCC; 32], MeshPacket::random_id());
    let not_an_envelope = MeshPacket::new(MeshPacket::random_id(), 1, vec![9; 8]).encode();
    for bytes in [Vec::new(), vec![0xFF; 3], not_an_envelope, group, elsewhere] {
        assert_eq!(inbound(&bytes, &ME), Err(Disposition::Consumed));
    }
}

#[test]
fn every_core_error_has_a_disposition() {
    use Disposition::{Consumed, Retry};
    let cases = [
        (CoreError::InvalidKey, Consumed),
        (CoreError::InvalidSignature, Consumed),
        (CoreError::MalformedBundle, Consumed),
        (CoreError::Decryption, Consumed),
        (CoreError::LegacyContactCard, Consumed),
        (CoreError::ResourceLimit("inbox"), Consumed),
        (
            CoreError::UnsupportedVersion {
                kind: "envelope",
                version: 9,
            },
            Consumed,
        ),
        (CoreError::UnsupportedCiphersuite(1), Consumed),
        (CoreError::GroupPolicy(PolicyError::Unauthorized), Consumed),
        (CoreError::Mls("merge"), Consumed),
        (CoreError::ClientFull("pending effects"), Retry),
        (CoreError::GroupBusy("group mutation"), Retry),
        (CoreError::Entropy, Retry),
        (CoreError::Serialization, Retry),
        (CoreError::Persistence(StorageError::Unavailable), Retry),
        (CoreError::Identity(IdentityError::SigningFailed), Retry),
    ];
    for (error, disposition) in cases {
        assert_eq!(failure_disposition(&error), disposition, "{error:?}");
    }
}
