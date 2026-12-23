// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use super::*;
use crate::group::protocol::{GROUP_CHALLENGE_DOMAIN, GROUP_REGISTRATION_DOMAIN};
use crate::signing::{PUBLIC_KEY_BYTES, PublicKey};

#[test]
fn admission_work_is_bound_to_challenge_and_registration() {
    let registration = registration(3);
    let transcript = registration_transcript(
        registration.coordination_id,
        registration.authorization_generation,
        registration.permanent_controller_public_key,
        &registration.capabilities,
    );
    let challenge = [7_u8; 32];
    let solution = (0_u64..)
        .find(|nonce| verify_admission_solution(&challenge, &transcript, &nonce.to_be_bytes(), 12))
        .unwrap()
        .to_be_bytes();
    assert!(verify_admission_solution(
        &challenge,
        &transcript,
        &solution,
        12
    ));
    assert!(!verify_admission_solution(
        &[8; 32],
        &transcript,
        &solution,
        12
    ));
    let mut other = transcript.clone();
    other.push(1);
    assert!(!verify_admission_solution(
        &challenge, &other, &solution, 12
    ));
}

struct SignedRegistration {
    controller: SigningKey,
    reader: SigningKey,
    registrations: Vec<CapabilityRegistration>,
    wires: Vec<CapabilityWire>,
    transcript: Vec<u8>,
}

fn wire(capability: &CapabilityRegistration) -> CapabilityWire {
    CapabilityWire {
        capability_id: hex::encode(capability.capability_id),
        public_key: hex::encode(capability.public_key.as_bytes()),
        can_append: capability.can_append,
        can_read: capability.can_read,
        can_control: capability.can_control,
    }
}

fn signed_registration() -> SignedRegistration {
    let controller = SigningKey::from_seed(&[41; 32]);
    let reader = SigningKey::from_seed(&[42; 32]);
    let registrations = vec![
        CapabilityRegistration {
            capability_id: [81; 32],
            public_key: controller.public_key(),
            can_append: true,
            can_read: true,
            can_control: true,
        },
        CapabilityRegistration {
            capability_id: [82; 32],
            public_key: reader.public_key(),
            can_append: true,
            can_read: true,
            can_control: false,
        },
    ];
    let wires = registrations.iter().map(wire).collect();
    let transcript = registration_transcript([7; 32], 0, controller.public_key(), &registrations);
    SignedRegistration {
        controller,
        reader,
        registrations,
        wires,
        transcript,
    }
}

fn verify(
    signed: &SignedRegistration,
    wires: &[CapabilityWire],
    signature: &str,
) -> Result<GroupRegistration, StoreError> {
    verify_registration(
        &hex::encode([7; 32]),
        0,
        &hex::encode(signed.controller.public_key().as_bytes()),
        wires,
        signature,
    )
}

#[test]
fn group_registration_verifies_the_controller_ml_dsa_signature() {
    let signed = signed_registration();
    let valid = encode_signature(&signed.controller.sign(&signed.transcript));
    let registration = verify(&signed, &signed.wires, &valid).unwrap();
    assert_eq!(registration.capabilities, signed.registrations);

    let wrong_key = encode_signature(&signed.reader.sign(&signed.transcript));
    assert_eq!(
        verify(&signed, &signed.wires, &wrong_key),
        Err(StoreError::Unauthorized)
    );

    let mut other_domain = signed.transcript.clone();
    other_domain.splice(
        ..GROUP_CHALLENGE_DOMAIN.len(),
        GROUP_CHALLENGE_DOMAIN.iter().copied(),
    );
    let wrong_domain = encode_signature(&signed.controller.sign(&other_domain));
    assert_eq!(
        verify(&signed, &signed.wires, &wrong_domain),
        Err(StoreError::Unauthorized)
    );

    let truncated = valid[..valid.len() - 4].to_string();
    let classical = B64.encode([1_u8; 64]);
    for signature in [truncated, classical] {
        assert_eq!(
            verify(&signed, &signed.wires, &signature),
            Err(StoreError::InvalidRegistration)
        );
    }
}

#[test]
fn ed25519_sized_or_truncated_registration_keys_are_invalid_registrations() {
    let signed = signed_registration();
    let valid = encode_signature(&signed.controller.sign(&signed.transcript));
    let full = hex::encode(signed.reader.public_key().as_bytes());
    for key in [hex::encode([42_u8; 32]), full[..full.len() - 2].to_string()] {
        let mut wires = signed.wires.clone();
        wires[1].public_key = key.clone();
        assert_eq!(
            verify(&signed, &wires, &valid),
            Err(StoreError::InvalidRegistration)
        );
        assert_eq!(
            verify_registration(&hex::encode([7; 32]), 0, &key, &signed.wires, &valid),
            Err(StoreError::InvalidRegistration)
        );
    }
}

#[test]
fn group_challenge_verifies_the_capability_ml_dsa_signature() {
    let signed = signed_registration();
    let capability = GroupCapability {
        coordination_id: [7; 32],
        capability_id: [82; 32],
        public_key: signed.reader.public_key(),
    };
    let nonce = [8; 32];
    let transcript = challenge_transcript(&capability, &nonce);
    let valid = encode_signature(&signed.reader.sign(&transcript));
    assert!(verify_challenge(&capability, &nonce, &valid));
    assert!(!verify_challenge(&capability, &[9; 32], &valid));

    let wrong_key = encode_signature(&signed.controller.sign(&transcript));
    assert!(!verify_challenge(&capability, &nonce, &wrong_key));

    let mut other_domain = transcript.clone();
    other_domain.splice(
        ..GROUP_REGISTRATION_DOMAIN.len(),
        GROUP_REGISTRATION_DOMAIN.iter().copied(),
    );
    let wrong_domain = encode_signature(&signed.reader.sign(&other_domain));
    assert!(!verify_challenge(&capability, &nonce, &wrong_domain));

    assert!(!verify_challenge(
        &capability,
        &nonce,
        &valid[..valid.len() - 4]
    ));
    assert!(!verify_challenge(
        &capability,
        &nonce,
        &B64.encode([1_u8; 64])
    ));
}

#[test]
fn pigeon_core_challenge_signature_verifies_at_the_relay() {
    let keypair = pigeon_core::SigningKeypair::from_seed(&[43; 32]);
    let capability = GroupCapability {
        coordination_id: [7; 32],
        capability_id: [82; 32],
        public_key: crate::signing::PublicKey::from_bytes(keypair.public_key().as_slice()).unwrap(),
    };
    let nonce = [8; 32];
    let signature = keypair.sign(&challenge_transcript(&capability, &nonce));
    assert!(verify_challenge(
        &capability,
        &nonce,
        &B64.encode(signature.as_bytes())
    ));
}

fn hello(min_protocol_version: u32, max_protocol_version: u32) -> Option<u32> {
    let mut negotiated = None;
    let reply = gate_group_message(
        GroupClientMsg::Hello {
            min_protocol_version,
            max_protocol_version,
        },
        &mut negotiated,
    );
    match reply {
        GroupProtocolGate::Reply(GroupServerMsg::Compatible {
            protocol_version, ..
        }) => {
            assert_eq!(negotiated, Some(protocol_version));
            Some(protocol_version)
        }
        GroupProtocolGate::Reply(GroupServerMsg::Incompatible { .. }) => {
            assert_eq!(negotiated, None);
            None
        }
        _ => panic!("hello must be answered with compatible or incompatible"),
    }
}

#[test]
fn group_hello_selects_the_highest_shared_version_from_9_to_10() {
    assert_eq!(hello(9, 9), Some(9));
    assert_eq!(hello(8, 9), Some(9));
    assert_eq!(hello(9, 10), Some(10));
    assert_eq!(hello(10, 12), Some(10));
    assert_eq!(hello(1, 40), Some(10));
    assert_eq!(hello(8, 8), None);
    assert_eq!(hello(11, 12), None);
    assert_eq!(hello(10, 9), None);
}

#[test]
fn group_messages_before_hello_are_refused() {
    let mut negotiated = None;
    assert!(matches!(
        gate_group_message(GroupClientMsg::CoordinatorKey, &mut negotiated),
        GroupProtocolGate::Reply(GroupServerMsg::Error { .. })
    ));
    assert_eq!(negotiated, None);
}

#[test]
fn group_wake_and_error_frames_disclose_no_group_metadata() {
    assert_eq!(
        serde_json::to_string(&GroupServerMsg::Wake).unwrap(),
        r#"{"type":"wake"}"#
    );
    assert_eq!(
        serde_json::to_string(&GroupServerMsg::Error {
            message: "group operation rejected".into(),
        })
        .unwrap(),
        r#"{"type":"error","message":"group operation rejected"}"#
    );
}

/// The fixed vector `pigeon-client`'s admission solver is tested against
/// (`crates/pigeon-client/src/group_relay/tests/admission.rs`): the corpus
/// registration, challenge `0a` repeated, 18 bits, answer `0x98a8`.
#[test]
fn the_client_admission_vector_passes_the_relay_verifier() {
    let key = PublicKey::from_bytes(&[0x07; PUBLIC_KEY_BYTES]).unwrap();
    let coordination_id: [u8; 32] = std::array::from_fn(|index| index as u8);
    let capabilities = [CapabilityRegistration {
        capability_id: [0x06; 32],
        public_key: key,
        can_append: true,
        can_read: true,
        can_control: true,
    }];
    let transcript = registration_transcript(coordination_id, 3, key, &capabilities);
    let answer = 0x98a8_u64.to_be_bytes();
    assert!(verify_admission_solution(
        &[0x0a; 32],
        &transcript,
        &answer,
        18
    ));
    assert!(!verify_admission_solution(
        &[0x0a; 32],
        &transcript,
        &(0x98a7_u64).to_be_bytes(),
        18
    ));
}
