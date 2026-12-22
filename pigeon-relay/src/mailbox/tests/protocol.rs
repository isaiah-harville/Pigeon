// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn protocol_negotiation_selects_the_highest_overlap() {
    assert_eq!(
        select_protocol(1, PROTOCOL_MAX_VERSION),
        Some(PROTOCOL_MAX_VERSION)
    );
    assert_eq!(
        select_protocol(PROTOCOL_MIN_VERSION, PROTOCOL_MIN_VERSION),
        Some(5)
    );
    assert_eq!(select_protocol(5, 6), Some(6));
    assert_eq!(select_protocol(6, 9), Some(6));
    assert_eq!(select_protocol(7, 9), None);
}

#[test]
fn protocol_negotiation_rejects_disjoint_and_invalid_ranges() {
    assert_eq!(select_protocol(1, 1), None);
    assert_eq!(select_protocol(1, 0), None);
    assert_eq!(select_protocol(2, 3), None, "Ed25519 clients are refused");
    assert_eq!(
        select_protocol(4, 4),
        None,
        "raw-nonce challenge clients are refused"
    );
}

#[test]
fn hello_and_compatible_frames_use_the_documented_json_shape() {
    let hello: ClientMsg = serde_json::from_str(
        r#"{"type":"hello","min_protocol_version":2,"max_protocol_version":2}"#,
    )
    .unwrap();
    assert!(matches!(hello, ClientMsg::Hello { .. }));
    assert_eq!(
        serde_json::to_string(&ServerMsg::Compatible {
            protocol_version: 2,
            relay_version: "0.2.0".into(),
            min_protocol_version: 2,
            max_protocol_version: 2,
        })
        .unwrap(),
        r#"{"type":"compatible","protocol_version":2,"relay_version":"0.2.0","min_protocol_version":2,"max_protocol_version":2}"#
    );
}

#[test]
fn incompatible_frame_identifies_the_relay_release_and_protocol_range() {
    assert_eq!(
        serde_json::to_string(&ServerMsg::Incompatible {
            relay_version: "0.2.0".into(),
            min_protocol_version: 2,
            max_protocol_version: 3,
        })
        .unwrap(),
        r#"{"type":"incompatible","relay_version":"0.2.0","min_protocol_version":2,"max_protocol_version":3}"#
    );
}

#[test]
fn mailbox_operations_are_rejected_until_protocol_negotiation_succeeds() {
    let mut negotiated = None;
    let publish: ClientMsg =
        serde_json::from_str(r#"{"type":"publish","recipient":"00","ciphertext":"Y2lwaGVy"}"#)
            .unwrap();

    assert!(matches!(
        gate_protocol_message(publish, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Error { .. })
    ));
    assert_eq!(negotiated, None);

    let incompatible: ClientMsg = serde_json::from_str(
        r#"{"type":"hello","min_protocol_version":1,"max_protocol_version":1}"#,
    )
    .unwrap();
    assert!(matches!(
        gate_protocol_message(incompatible, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Incompatible { .. })
    ));
    assert_eq!(negotiated, None);
}

#[test]
fn compatible_hello_unlocks_mailbox_operations() {
    let mut negotiated = None;
    let hello: ClientMsg = serde_json::from_str(
        r#"{"type":"hello","min_protocol_version":5,"max_protocol_version":5}"#,
    )
    .unwrap();
    assert!(matches!(
        gate_protocol_message(hello, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Compatible {
            protocol_version: 5,
            ..
        })
    ));
    assert_eq!(negotiated, Some(5));

    let auth: ClientMsg =
        serde_json::from_str(r#"{"type":"auth","public_key":"00","signature":"c2ln"}"#).unwrap();
    assert!(matches!(
        gate_protocol_message(auth, &mut negotiated),
        ProtocolGate::Proceed(ClientMsg::Auth { .. })
    ));
}

#[test]
fn valid_address_requires_exactly_32_bytes() {
    assert!(parse_address(&addr(0xAB)).is_some());
    assert!(parse_address("dead").is_none());
    assert!(parse_address(&"ab".repeat(33)).is_none());
    assert!(parse_address(&"zz".repeat(32)).is_none());
}

struct Owner {
    key: SigningKey,
    address: [u8; ADDRESS_BYTES],
    key_hex: String,
}

fn owner(seed: u8) -> Owner {
    let key = SigningKey::from_seed(&[seed; 32]);
    Owner {
        address: mailbox_address(&key.public_key()),
        key_hex: hex::encode(key.public_key().as_bytes()),
        key,
    }
}

#[test]
fn mailbox_address_is_the_domain_separated_key_digest() {
    let owner = owner(7);
    let mut expected = Sha256::new();
    expected.update(b"pigeon/mailbox-address/v1");
    expected.update(owner.key.public_key().as_bytes());
    assert_eq!(owner.address, <[u8; 32]>::from(expected.finalize()));
    assert_ne!(
        owner.address,
        <[u8; 32]>::from(Sha256::digest(owner.key.public_key().as_bytes()))
    );
}

#[test]
fn verify_ownership_accepts_the_address_owner_signature() {
    let owner = owner(7);
    let nonce = [9_u8; 32];
    let signature = encode_signature(&owner.key.sign(&challenge_transcript(&nonce)));
    assert!(verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &signature
    ));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &[0; 32],
        &signature
    ));
}

#[test]
fn verify_ownership_refuses_a_key_that_does_not_hash_to_the_address() {
    let owner = owner(7);
    let other = owner_with_signature(8);
    assert!(!verify_ownership(
        &owner.address,
        &other.0.key_hex,
        &[9; 32],
        &other.1
    ));
    assert!(!verify_ownership(
        &other.0.address,
        &owner.key_hex,
        &[9; 32],
        &other.1
    ));
}

fn owner_with_signature(seed: u8) -> (Owner, String) {
    let owner = owner(seed);
    let signature = encode_signature(&owner.key.sign(&challenge_transcript(&[9; 32])));
    (owner, signature)
}

#[test]
fn verify_ownership_refuses_wrong_domain_truncated_and_classical_inputs() {
    let owner = owner(7);
    let nonce = [9_u8; 32];
    let valid = encode_signature(&owner.key.sign(&challenge_transcript(&nonce)));
    let mut prefixed = b"pigeon.relay.group.challenge.v2".to_vec();
    prefixed.extend_from_slice(&nonce);
    let wrong_domain = encode_signature(&owner.key.sign(&prefixed));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &wrong_domain
    ));
    let mut next_version = b"pigeon/mailbox-challenge/v2".to_vec();
    next_version.extend_from_slice(&nonce);
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &encode_signature(&owner.key.sign(&next_version))
    ));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &valid[..valid.len() - 4]
    ));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &B64.encode([1_u8; 64])
    ));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        "not base64!!"
    ));
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex[..owner.key_hex.len() - 2],
        &nonce,
        &valid
    ));

    let classical_key = [5_u8; 32];
    assert!(!verify_ownership(
        &classical_key,
        &hex::encode(classical_key),
        &nonce,
        &B64.encode([1_u8; 64])
    ));
}

#[test]
fn verify_ownership_refuses_a_signature_over_the_raw_nonce() {
    let owner = owner(7);
    let nonce = [9_u8; 32];
    assert!(!verify_ownership(
        &owner.address,
        &owner.key_hex,
        &nonce,
        &encode_signature(&owner.key.sign(&nonce))
    ));
}

#[test]
fn relay_challenge_transcript_matches_pigeon_core_byte_for_byte() {
    for nonce in [[0_u8; 32], [9; 32], [0xFF; 32]] {
        assert_eq!(
            challenge_transcript(&nonce),
            pigeon_core::mailbox_challenge_transcript(&nonce)
        );
    }
    assert!(challenge_transcript(&[9; 32]).starts_with(b"pigeon/mailbox-challenge/v1"));
}

#[test]
fn pigeon_core_mailbox_challenge_signature_proves_ownership() {
    let keypair = pigeon_core::SigningKeypair::from_seed(&[44; 32]);
    let key = crate::signing::PublicKey::from_bytes(keypair.public_key().as_slice()).unwrap();
    let nonce = [9_u8; 32];
    let signature = B64.encode(keypair.sign_mailbox_challenge(&nonce).as_bytes());
    assert!(verify_ownership(
        &mailbox_address(&key),
        &hex::encode(key.as_bytes()),
        &nonce,
        &signature
    ));
    assert!(!verify_ownership(
        &mailbox_address(&key),
        &hex::encode(key.as_bytes()),
        &[8; 32],
        &signature
    ));
}
