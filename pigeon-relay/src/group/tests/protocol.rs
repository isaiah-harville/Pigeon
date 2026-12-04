// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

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

#[test]
fn group_registration_and_challenge_require_valid_capability_signatures() {
    let controller = SigningKey::from_bytes(&[41; 32]);
    let reader = SigningKey::from_bytes(&[42; 32]);
    let registrations = vec![
        CapabilityRegistration {
            capability_id: [81; 32],
            public_key: controller.verifying_key().to_bytes(),
            can_append: true,
            can_read: true,
            can_control: true,
        },
        CapabilityRegistration {
            capability_id: [82; 32],
            public_key: reader.verifying_key().to_bytes(),
            can_append: true,
            can_read: true,
            can_control: false,
        },
    ];
    let wires = registrations
        .iter()
        .map(|capability| CapabilityWire {
            capability_id: hex::encode(capability.capability_id),
            public_key: hex::encode(capability.public_key),
            can_append: capability.can_append,
            can_read: capability.can_read,
            can_control: capability.can_control,
        })
        .collect::<Vec<_>>();
    let permanent = controller.verifying_key().to_bytes();
    let transcript = registration_transcript([7; 32], 0, permanent, &registrations);
    let signature = B64.encode(controller.sign(&transcript).to_bytes());
    assert!(verify_registration(
        &hex::encode([7; 32]),
        0,
        &hex::encode(permanent),
        &wires,
        &signature
    )
    .is_ok());

    let forged = B64.encode(reader.sign(&transcript).to_bytes());
    assert_eq!(
        verify_registration(
            &hex::encode([7; 32]),
            0,
            &hex::encode(permanent),
            &wires,
            &forged,
        ),
        Err(StoreError::Unauthorized)
    );

    let capability = GroupCapability {
        coordination_id: [7; 32],
        capability_id: [82; 32],
        public_key: reader.verifying_key().to_bytes(),
    };
    let nonce = [8; 32];
    let challenge_signature = B64.encode(
        reader
            .sign(&challenge_transcript(&capability, &nonce))
            .to_bytes(),
    );
    assert!(verify_challenge(&capability, &nonce, &challenge_signature));
    assert!(!verify_challenge(
        &capability,
        &[9; 32],
        &challenge_signature
    ));
}

#[test]
fn group_protocol_requires_current_version_negotiation() {
    let mut negotiated = false;
    assert!(matches!(
        gate_group_message(
            GroupClientMsg::Hello {
                min_protocol_version: 1,
                max_protocol_version: 1,
            },
            &mut negotiated
        ),
        GroupProtocolGate::Reply(GroupServerMsg::Incompatible { .. })
    ));
    assert!(!negotiated);
    assert!(matches!(
        gate_group_message(
            GroupClientMsg::Hello {
                min_protocol_version: 1,
                max_protocol_version: 7,
            },
            &mut negotiated
        ),
        GroupProtocolGate::Reply(GroupServerMsg::Compatible {
            protocol_version: 7,
            ..
        })
    ));
    assert!(negotiated);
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
