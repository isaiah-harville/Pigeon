// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use crate::coordinator::protocol::{CandidateWire, ReceiptWire};
use crate::corpus::{
    assert_covers, base64_of, frames, hex_of, nonce, public_key, push_token, signature, CIPHERTEXT,
    RELAY_VERSION, TIMESTAMP,
};

use super::{CapabilityWire, GroupClientMsg, GroupServerMsg};
use crate::group::protocol::GroupEntryWire;

const PROTOCOL: &str = "group-v9";
const CANDIDATE: &str = "BQY=";

fn coordination_id() -> String {
    hex::encode((0..32).collect::<Vec<u8>>())
}

fn capability_id() -> String {
    hex_of(0x06, 32)
}

fn locator() -> String {
    hex_of(0x2a, 32)
}

fn capabilities() -> Vec<CapabilityWire> {
    vec![CapabilityWire {
        capability_id: capability_id(),
        public_key: public_key(),
        can_append: true,
        can_read: true,
        can_control: true,
    }]
}

fn register(admission_solution: Option<String>) -> GroupClientMsg {
    GroupClientMsg::Register {
        coordination_id: coordination_id(),
        authorization_generation: 3,
        permanent_controller_public_key: public_key(),
        capabilities: capabilities(),
        signature: signature(),
        admission_solution,
    }
}

fn receipt() -> ReceiptWire {
    ReceiptWire {
        coordination_id: coordination_id(),
        sequence: 7,
        prior_receipt_hash: hex_of(0x33, 32),
        claimed_base_epoch: 6,
        entry_hash: hex_of(0x44, 32),
        signature: signature(),
    }
}

fn client_frames() -> Vec<(&'static str, GroupClientMsg)> {
    vec![
        (
            "client-hello",
            GroupClientMsg::Hello {
                min_protocol_version: 9,
                max_protocol_version: 9,
            },
        ),
        ("client-register", register(None)),
        (
            "client-register-admitted",
            register(Some(base64_of(0x05, 8))),
        ),
        (
            "client-authenticate",
            GroupClientMsg::Authenticate {
                coordination_id: coordination_id(),
                capability_id: capability_id(),
            },
        ),
        (
            "client-auth",
            GroupClientMsg::Auth {
                signature: signature(),
            },
        ),
        (
            "client-append",
            GroupClientMsg::Append {
                ciphertext: CIPHERTEXT.into(),
            },
        ),
        ("client-fetch", GroupClientMsg::Fetch { after_cursor: 41 }),
        ("client-advance", GroupClientMsg::Advance { sequence: 42 }),
        (
            "client-replace_capabilities",
            GroupClientMsg::ReplaceCapabilities {
                expected_generation: 3,
                new_generation: 4,
                permanent_controller_public_key: public_key(),
                capabilities: capabilities(),
            },
        ),
        (
            "client-revoke_group",
            GroupClientMsg::RevokeGroup {
                expected_generation: 4,
            },
        ),
        (
            "client-register_push",
            GroupClientMsg::RegisterPush {
                token: push_token(),
            },
        ),
        (
            "client-unregister_push",
            GroupClientMsg::UnregisterPush {
                token: push_token(),
            },
        ),
        ("client-coordinator_key", GroupClientMsg::CoordinatorKey),
        (
            "client-coordinator_submit",
            GroupClientMsg::CoordinatorSubmit {
                claimed_base_epoch: 6,
                candidate: CANDIDATE.into(),
            },
        ),
        (
            "client-coordinator_fetch",
            GroupClientMsg::CoordinatorFetch { after_sequence: 12 },
        ),
        (
            "client-deposit_welcome",
            GroupClientMsg::DepositWelcome {
                locator: locator(),
                welcome: CIPHERTEXT.into(),
                readers: 13,
            },
        ),
        (
            "client-fetch_welcome",
            GroupClientMsg::FetchWelcome { locator: locator() },
        ),
    ]
}

fn server_frames() -> Vec<(&'static str, GroupServerMsg)> {
    vec![
        (
            "server-compatible",
            GroupServerMsg::Compatible {
                protocol_version: 9,
                relay_version: RELAY_VERSION.into(),
            },
        ),
        (
            "server-incompatible",
            GroupServerMsg::Incompatible {
                protocol_version: 9,
                relay_version: RELAY_VERSION.into(),
            },
        ),
        (
            "server-challenge",
            GroupServerMsg::Challenge { nonce: nonce() },
        ),
        (
            "server-registration_challenge",
            GroupServerMsg::RegistrationChallenge {
                nonce: base64_of(0x0a, 32),
                difficulty: 18,
            },
        ),
        ("server-registered", GroupServerMsg::Registered),
        ("server-appended", GroupServerMsg::Appended { sequence: 42 }),
        (
            "server-entries",
            GroupServerMsg::Entries {
                entries: vec![GroupEntryWire {
                    sequence: 42,
                    ciphertext: CIPHERTEXT.into(),
                    timestamp: TIMESTAMP,
                }],
            },
        ),
        ("server-wake", GroupServerMsg::Wake),
        ("server-ok", GroupServerMsg::Ok),
        ("server-replaced", GroupServerMsg::Replaced),
        (
            "server-error",
            GroupServerMsg::Error {
                message: "unauthorized".into(),
            },
        ),
        (
            "server-coordinator_key",
            GroupServerMsg::CoordinatorKey {
                public_key: public_key(),
            },
        ),
        (
            "server-coordinator_receipt",
            GroupServerMsg::CoordinatorReceipt { receipt: receipt() },
        ),
        (
            "server-coordinator_candidates",
            GroupServerMsg::CoordinatorCandidates {
                candidates: vec![CandidateWire {
                    receipt: receipt(),
                    candidate: CANDIDATE.into(),
                    timestamp: TIMESTAMP,
                }],
            },
        ),
        (
            "server-welcome_deposited",
            GroupServerMsg::WelcomeDeposited { locator: locator() },
        ),
        (
            "server-welcome_drop",
            GroupServerMsg::WelcomeDrop {
                locator: locator(),
                welcome: CIPHERTEXT.into(),
            },
        ),
        (
            "server-welcome_missing",
            GroupServerMsg::WelcomeMissing { locator: locator() },
        ),
    ]
}

#[test]
fn the_corpus_holds_every_group_frame_the_tests_name() {
    let names = client_frames()
        .into_iter()
        .map(|(name, _)| name)
        .chain(server_frames().into_iter().map(|(name, _)| name))
        .map(String::from);
    assert_covers(&frames(PROTOCOL), names);
}

#[test]
fn client_frames_in_the_corpus_parse_to_their_messages() {
    let corpus = frames(PROTOCOL);
    for (name, expected) in client_frames() {
        let parsed: GroupClientMsg = serde_json::from_value(corpus[name].clone())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(parsed, expected, "{name}");
    }
}

#[test]
fn server_frames_serialize_to_the_corpus() {
    let corpus = frames(PROTOCOL);
    for (name, message) in server_frames() {
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            corpus[name],
            "{name}"
        );
    }
}
