// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client side of the golden relay frames in `proto/relay/mailbox-v5/`
//! and `proto/relay/group-v9/`, which the relay and the app test against too.
//! The client says `hello` in protocol 6 and 10, so those frames are checked
//! in `wire_corpus_live_tests`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use pigeon_core::{Signature, SigningPublicKey, SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

use super::wire::{parse, ClientFrame, ServerFrame};

const REQUEST_ID: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
const ENVELOPE_ID: &str = "0123456789abcdef0123456789abcdef";

const MAILBOX: &str = "mailbox-v5";
const GROUP: &str = "group-v9";

pub(super) fn corpus_dir(protocol: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../proto/relay")
        .join(protocol)
}

pub(super) fn corpus(protocol: &str, name: &str) -> String {
    let path = corpus_dir(protocol).join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn client_frames() -> Vec<(&'static str, ClientFrame<'static>)> {
    let public_key = SigningPublicKey::from_bytes(&[0x07; SIGNING_PUBLIC_KEY_BYTES]).unwrap();
    let signature = Signature::from_bytes(&[0x08; SIGNATURE_BYTES]).unwrap();
    vec![
        ("client-subscribe", ClientFrame::subscribe(&[0xab; 32])),
        ("client-auth", ClientFrame::auth(&public_key, &signature)),
        ("client-ack", ClientFrame::Ack { id: ENVELOPE_ID }),
        (
            "client-register_push",
            ClientFrame::RegisterPush {
                token: "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            },
        ),
        (
            "client-unregister_push",
            ClientFrame::UnregisterPush {
                token: "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            },
        ),
        (
            "client-publish",
            ClientFrame::Publish {
                recipient: hex::encode([0xcd; 32]),
                ciphertext: "AQID",
                request_id: REQUEST_ID,
                delivery: None,
            },
        ),
        (
            "client-invite_publish",
            ClientFrame::InvitePublish {
                recipient: hex::encode([0xcd; 32]),
                ciphertext: "AQID",
                request_id: REQUEST_ID,
            },
        ),
        (
            "client-invite_subscribe",
            ClientFrame::invite_subscribe(&[0xab; 32]),
        ),
    ]
}

fn server_frames() -> Vec<(&'static str, ServerFrame)> {
    vec![
        (
            "server-compatible",
            ServerFrame::Compatible {
                protocol_version: 5,
            },
        ),
        (
            "server-incompatible",
            ServerFrame::Incompatible {
                min_protocol_version: 6,
                max_protocol_version: 7,
            },
        ),
        (
            "server-challenge",
            ServerFrame::Challenge { nonce: [0x09; 32] },
        ),
        (
            "server-envelope",
            ServerFrame::Envelope {
                id: ENVELOPE_ID.into(),
                ciphertext: "AQID".into(),
            },
        ),
        (
            "server-published",
            ServerFrame::Published {
                request_id: Some(REQUEST_ID.into()),
            },
        ),
        (
            "server-ok",
            ServerFrame::Ok {
                detail: Some("subscribed".into()),
            },
        ),
        (
            "server-error",
            ServerFrame::Error {
                message: "rate limited".into(),
                request_id: Some(REQUEST_ID.into()),
            },
        ),
    ]
}

#[test]
fn the_client_covers_every_mailbox_frame_but_the_v5_hello() {
    let covered = client_frames()
        .into_iter()
        .map(|(name, _)| name)
        .chain(server_frames().into_iter().map(|(name, _)| name));
    assert_eq!(uncovered(MAILBOX, covered), ["client-hello"]);
}

#[test]
fn mailbox_client_frames_serialize_to_the_corpus() {
    for (name, frame) in client_frames() {
        let Message::Text(text) = frame.to_message() else {
            unreachable!()
        };
        let sent: Value = serde_json::from_str(&text).unwrap();
        let expected: Value = serde_json::from_str(&corpus(MAILBOX, name)).unwrap();
        assert_eq!(sent, expected, "{name}");
    }
}

#[test]
fn corpus_mailbox_server_frames_parse_to_their_frames() {
    for (name, expected) in server_frames() {
        let parsed = parse(&Message::Text(corpus(MAILBOX, name)));
        assert_eq!(parsed, Ok(Some(expected)), "{name}");
    }
}

/// Every file in `protocol`'s corpus that `covered` does not name.
pub(super) fn uncovered<'a>(protocol: &str, covered: impl Iterator<Item = &'a str>) -> Vec<String> {
    let corpus: BTreeSet<String> = std::fs::read_dir(corpus_dir(protocol))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            path.file_stem().unwrap().to_str().unwrap().to_owned()
        })
        .collect();
    let covered: BTreeSet<String> = covered.map(String::from).collect();
    corpus.difference(&covered).cloned().collect()
}

mod group {
    use pigeon_core::wire_proto as proto;
    use pigeon_core::{SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES};
    use serde_json::Value;
    use tokio_tungstenite::tungstenite::Message;

    use super::{corpus, uncovered, GROUP};
    use crate::group_relay::plan::{Control, EffectAction};
    use crate::group_relay::wire::{parse, Candidate, ClientFrame, Entry, Receipt, ServerFrame};

    const LOCATOR: [u8; 32] = [0x2a; 32];

    fn capabilities() -> Vec<proto::GroupRelayCapability> {
        vec![proto::GroupRelayCapability {
            public_key: vec![0x07; SIGNING_PUBLIC_KEY_BYTES],
            can_append: true,
            can_read: true,
            can_control: true,
            capability_id: vec![0x06; 32],
        }]
    }

    fn registration() -> proto::GroupRelayRegistration {
        proto::GroupRelayRegistration {
            version: 2,
            coordination_id: (0..32).collect(),
            capabilities: capabilities(),
            signature: vec![0x08; SIGNATURE_BYTES],
            authorization_generation: 3,
            permanent_controller_public_key: vec![0x07; SIGNING_PUBLIC_KEY_BYTES],
        }
    }

    /// Each frame built the way the session builds it.
    fn client_frames() -> Vec<(&'static str, ClientFrame)> {
        let coordination_id: [u8; 32] = std::array::from_fn(|index| index as u8);
        vec![
            (
                "client-register",
                EffectAction::Register(registration()).frame(0, false),
            ),
            (
                "client-register-admitted",
                ClientFrame::register(&registration(), Some([0x05; 8])),
            ),
            (
                "client-authenticate",
                ClientFrame::authenticate(&coordination_id, &[0x06; 32]),
            ),
            ("client-auth", ClientFrame::auth(&[0x08; SIGNATURE_BYTES])),
            (
                "client-append",
                EffectAction::Append {
                    ciphertext: vec![1, 2, 3],
                    delivery: proto::OutboundDelivery::Unspecified,
                }
                .frame(0, false),
            ),
            ("client-fetch", ClientFrame::Fetch { after_cursor: 41 }),
            ("client-advance", ClientFrame::Advance { sequence: 42 }),
            (
                "client-replace_capabilities",
                EffectAction::Control(Control::Replace {
                    expected_generation: 3,
                    new_generation: 4,
                    permanent_controller_public_key: vec![0x07; SIGNING_PUBLIC_KEY_BYTES],
                    capabilities: capabilities(),
                })
                .frame(0, false),
            ),
            (
                "client-revoke_group",
                EffectAction::Control(Control::Revoke {
                    expected_generation: 4,
                })
                .frame(0, false),
            ),
            ("client-coordinator_key", ClientFrame::CoordinatorKey),
            (
                "client-coordinator_submit",
                EffectAction::Submit {
                    claimed_base_epoch: 6,
                    candidate: vec![5, 6],
                }
                .frame(0, false),
            ),
            (
                "client-coordinator_fetch",
                EffectAction::FetchCoordinator.frame(12, false),
            ),
            (
                "client-deposit_welcome",
                EffectAction::DepositWelcome {
                    locator: LOCATOR,
                    welcome: vec![1, 2, 3],
                    readers: 13,
                }
                .frame(0, false),
            ),
            ("client-fetch_welcome", ClientFrame::fetch_welcome(&LOCATOR)),
        ]
    }

    fn receipt() -> Receipt {
        Receipt {
            coordination_id: std::array::from_fn(|index| index as u8),
            sequence: 7,
            prior_receipt_hash: [0x33; 32],
            claimed_base_epoch: 6,
            entry_hash: [0x44; 32],
            signature: vec![0x08; SIGNATURE_BYTES],
        }
    }

    fn server_frames() -> Vec<(&'static str, ServerFrame)> {
        let relay_version = Some("1.2.3".to_owned());
        vec![
            (
                "server-compatible",
                ServerFrame::Compatible {
                    protocol_version: 9,
                    relay_version: relay_version.clone(),
                },
            ),
            (
                "server-incompatible",
                ServerFrame::Incompatible {
                    protocol_version: 9,
                    relay_version,
                },
            ),
            (
                "server-challenge",
                ServerFrame::Challenge { nonce: [0x09; 32] },
            ),
            (
                "server-registration_challenge",
                ServerFrame::RegistrationChallenge {
                    nonce: [0x0a; 32],
                    difficulty: 18,
                },
            ),
            ("server-registered", ServerFrame::Registered),
            ("server-replaced", ServerFrame::Replaced),
            ("server-appended", ServerFrame::Appended { sequence: 42 }),
            (
                "server-entries",
                ServerFrame::Entries {
                    entries: vec![Entry {
                        sequence: 42,
                        ciphertext: vec![1, 2, 3],
                        timestamp: 1_700_000_000,
                    }],
                },
            ),
            ("server-wake", ServerFrame::Wake),
            ("server-ok", ServerFrame::Ok),
            (
                "server-error",
                ServerFrame::Error {
                    message: "unauthorized".into(),
                },
            ),
            (
                "server-coordinator_key",
                ServerFrame::CoordinatorKey {
                    public_key: vec![0x07; SIGNING_PUBLIC_KEY_BYTES],
                },
            ),
            (
                "server-coordinator_receipt",
                ServerFrame::CoordinatorReceipt { receipt: receipt() },
            ),
            (
                "server-coordinator_candidates",
                ServerFrame::CoordinatorCandidates {
                    candidates: vec![Candidate {
                        receipt: receipt(),
                        candidate: vec![5, 6],
                        timestamp: 1_700_000_000,
                    }],
                },
            ),
            (
                "server-welcome_deposited",
                ServerFrame::WelcomeDeposited { locator: LOCATOR },
            ),
            (
                "server-welcome_drop",
                ServerFrame::WelcomeDrop {
                    locator: LOCATOR,
                    welcome: vec![1, 2, 3],
                },
            ),
            (
                "server-welcome_missing",
                ServerFrame::WelcomeMissing { locator: LOCATOR },
            ),
        ]
    }

    #[test]
    fn the_client_covers_every_group_frame_but_push_and_the_v9_hello() {
        let covered = client_frames()
            .into_iter()
            .map(|(name, _)| name)
            .chain(server_frames().into_iter().map(|(name, _)| name));
        assert_eq!(
            uncovered(GROUP, covered),
            [
                "client-hello",
                "client-register_push",
                "client-unregister_push"
            ]
        );
    }

    #[test]
    fn group_client_frames_serialize_to_the_corpus() {
        for (name, frame) in client_frames() {
            let Message::Text(text) = frame.to_message() else {
                unreachable!()
            };
            let sent: Value = serde_json::from_str(&text).unwrap();
            let expected: Value = serde_json::from_str(&corpus(GROUP, name)).unwrap();
            assert_eq!(sent, expected, "{name}");
        }
    }

    #[test]
    fn corpus_group_server_frames_parse_to_their_frames() {
        for (name, expected) in server_frames() {
            let parsed = parse(&Message::Text(corpus(GROUP, name)));
            assert_eq!(parsed, Ok(Some(expected)), "{name}");
        }
    }
}
