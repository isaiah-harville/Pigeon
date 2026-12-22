// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use crate::coordinator::protocol::{CandidateWire, ReceiptWire};
use crate::corpus::{
    assert_corpus, base64_of, hex_of, nonce, public_key, push_token, signature, CIPHERTEXT,
    RELAY_VERSION, TIMESTAMP,
};

use super::{CapabilityWire, GroupClientMsg, GroupServerMsg};
use crate::group::protocol::GroupEntryWire;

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
                quiet: None,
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

fn v10_client_frames() -> Vec<(&'static str, GroupClientMsg)> {
    vec![
        (
            "client-hello",
            GroupClientMsg::Hello {
                min_protocol_version: 9,
                max_protocol_version: 10,
            },
        ),
        (
            "client-append-quiet",
            GroupClientMsg::Append {
                ciphertext: CIPHERTEXT.into(),
                quiet: Some(true),
            },
        ),
        (
            "client-signal",
            GroupClientMsg::Signal {
                ciphertext: CIPHERTEXT.into(),
            },
        ),
    ]
}

fn v10_server_frames() -> Vec<(&'static str, GroupServerMsg)> {
    vec![
        (
            "server-compatible",
            GroupServerMsg::Compatible {
                protocol_version: 10,
                relay_version: RELAY_VERSION.into(),
            },
        ),
        (
            "server-signal",
            GroupServerMsg::Signal {
                ciphertext: CIPHERTEXT.into(),
            },
        ),
    ]
}

#[test]
fn the_group_v9_corpus_matches_the_relay_frames() {
    assert_corpus("group-v9", client_frames(), server_frames());
}

#[test]
fn the_group_v10_corpus_matches_the_frames_protocol_10_adds() {
    assert_corpus("group-v10", v10_client_frames(), v10_server_frames());
}
