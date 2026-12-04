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
        Some(2)
    );
}

#[test]
fn protocol_negotiation_rejects_disjoint_and_invalid_ranges() {
    assert_eq!(select_protocol(1, 1), None);
    assert_eq!(select_protocol(1, 0), None);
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
    let mut negotiated = false;
    let publish: ClientMsg =
        serde_json::from_str(r#"{"type":"publish","recipient":"00","ciphertext":"Y2lwaGVy"}"#)
            .unwrap();

    assert!(matches!(
        gate_protocol_message(publish, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Error { .. })
    ));
    assert!(!negotiated);

    let incompatible: ClientMsg = serde_json::from_str(
        r#"{"type":"hello","min_protocol_version":1,"max_protocol_version":1}"#,
    )
    .unwrap();
    assert!(matches!(
        gate_protocol_message(incompatible, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Incompatible { .. })
    ));
    assert!(!negotiated);
}

#[test]
fn compatible_hello_unlocks_mailbox_operations() {
    let mut negotiated = false;
    let hello: ClientMsg = serde_json::from_str(
        r#"{"type":"hello","min_protocol_version":2,"max_protocol_version":2}"#,
    )
    .unwrap();
    assert!(matches!(
        gate_protocol_message(hello, &mut negotiated),
        ProtocolGate::Reply(ServerMsg::Compatible {
            protocol_version: 2,
            ..
        })
    ));
    assert!(negotiated);

    let auth: ClientMsg = serde_json::from_str(r#"{"type":"auth","signature":"c2ln"}"#).unwrap();
    assert!(matches!(
        gate_protocol_message(auth, &mut negotiated),
        ProtocolGate::Proceed(ClientMsg::Auth { .. })
    ));
}

#[test]
fn valid_address_requires_exactly_32_bytes() {
    assert!(is_valid_address(&addr(0xAB)));
    assert!(!is_valid_address("dead"));
    assert!(!is_valid_address(&"ab".repeat(33)));
    assert!(!is_valid_address(&"zz".repeat(32)));
}

#[test]
fn verify_ownership_accepts_valid_and_rejects_forgery() {
    let sk = SigningKey::from_bytes(&[7u8; 32]);
    let mailbox = hex::encode(sk.verifying_key().to_bytes());
    let nonce = [9u8; 32];
    let sig_b64 = B64.encode(sk.sign(&nonce).to_bytes());

    assert!(verify_ownership(&mailbox, &nonce, &sig_b64));
    assert!(!verify_ownership(&mailbox, &[0u8; 32], &sig_b64));
    let other = hex::encode(
        SigningKey::from_bytes(&[8u8; 32])
            .verifying_key()
            .to_bytes(),
    );
    assert!(!verify_ownership(&other, &nonce, &sig_b64));
    assert!(!verify_ownership(&mailbox, &nonce, "not base64!!"));
    assert!(!verify_ownership("xyz", &nonce, &sig_b64));
}
