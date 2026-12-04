// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

/// The outcome every kind gets for a well-formed item. The match has no
/// wildcard, so a new `OutboundKind` fails to compile until it is routed.
fn expected(kind: Kind) -> &'static str {
    match kind {
        Kind::Unspecified => "unroutable kind",
        Kind::Pairwise => "pairwise",
        Kind::GroupMessage => "group append",
        Kind::GroupCoordinator => "coordinator",
        Kind::GroupRelayRegistration => "registration",
        Kind::GroupRelayControl => "control",
        Kind::GroupWelcomeDrop => "welcome deposit",
        Kind::GroupWelcomeFetch => "welcome fetch",
        Kind::GroupInviteRequest | Kind::GroupInviteReply | Kind::GroupInviteMaterial => {
            "invite publish"
        }
        Kind::GroupJoinRequest
        | Kind::GroupJoinMaterial
        | Kind::GroupWelcome
        | Kind::GroupLeaveProposal
        | Kind::Mesh => "no transport",
    }
}

fn well_formed(kind: Kind) -> proto::OutboundItem {
    match kind {
        Kind::Pairwise => item(kind, &ID, chat_message()),
        Kind::GroupRelayRegistration => item(kind, &ID, registration().encode_to_vec()),
        Kind::GroupRelayControl => item(kind, &ID, control().encode_to_vec()),
        Kind::GroupCoordinator => item(kind, &ID, submission().encode_to_vec()),
        Kind::GroupWelcomeDrop => item(kind, &ID, welcome_drop().encode_to_vec()),
        Kind::GroupInviteRequest | Kind::GroupInviteReply | Kind::GroupInviteMaterial => {
            item(kind, &key(), vec![4; 20])
        }
        _ => item(kind, &ID, vec![4; 20]),
    }
}

fn outcome(result: Result<Action, Unroutable>) -> &'static str {
    match result {
        Ok(Action::Pairwise(_)) => "pairwise",
        Ok(Action::GroupAppend { .. }) => "group append",
        Ok(Action::GroupRegistration { .. }) => "registration",
        Ok(Action::GroupControl(_)) => "control",
        Ok(Action::CoordinatorSubmit { .. } | Action::CoordinatorFetch { .. }) => "coordinator",
        Ok(Action::WelcomeDeposit { .. }) => "welcome deposit",
        Ok(Action::WelcomeFetch { .. }) => "welcome fetch",
        Ok(Action::InvitePublish { .. }) => "invite publish",
        Err(Unroutable::Kind(_)) => "unroutable kind",
        Err(Unroutable::NoTransport(_)) => "no transport",
        Err(_) => "malformed",
    }
}

const KINDS: [Kind; 16] = [
    Kind::Unspecified,
    Kind::Pairwise,
    Kind::GroupMessage,
    Kind::GroupCoordinator,
    Kind::GroupJoinRequest,
    Kind::Mesh,
    Kind::GroupJoinMaterial,
    Kind::GroupWelcome,
    Kind::GroupRelayRegistration,
    Kind::GroupRelayControl,
    Kind::GroupLeaveProposal,
    Kind::GroupInviteRequest,
    Kind::GroupInviteReply,
    Kind::GroupInviteMaterial,
    Kind::GroupWelcomeDrop,
    Kind::GroupWelcomeFetch,
];

#[test]
fn every_outbound_kind_has_a_route() {
    for raw in 0..=32 {
        if let Ok(kind) = Kind::try_from(raw) {
            assert!(KINDS.contains(&kind), "{kind:?} is missing from KINDS");
        }
    }
    for kind in KINDS {
        assert_eq!(
            outcome(route(&well_formed(kind))),
            expected(kind),
            "{kind:?}"
        );
    }
}

#[test]
fn unknown_and_reserved_kind_values_are_unroutable() {
    for raw in [11, 12, 13, 19, 99, -1] {
        let mut unknown = item(Kind::Pairwise, &ID, chat_message());
        unknown.kind = raw;
        assert_eq!(route(&unknown), Err(Unroutable::Kind(raw)));
    }
}

#[test]
fn identity_addressed_group_controls_have_no_raw_transport() {
    for kind in [
        Kind::GroupJoinRequest,
        Kind::GroupJoinMaterial,
        Kind::GroupWelcome,
        Kind::GroupLeaveProposal,
        Kind::Mesh,
    ] {
        assert_eq!(
            route(&item(kind, &key(), vec![1])),
            Err(Unroutable::NoTransport(kind))
        );
    }
}

fn links(item: &proto::OutboundItem) -> PairwiseLinks {
    match route(item) {
        Ok(Action::Pairwise(pairwise)) => pairwise.links,
        other => panic!("expected a pairwise route, got {other:?}"),
    }
}

#[test]
fn a_chat_message_goes_to_the_relay_mailbox_only() {
    let message = item(Kind::Pairwise, &ID, chat_message());
    assert_eq!(
        route(&message),
        Ok(Action::Pairwise(Pairwise {
            recipient: ID,
            payload: chat_message(),
            links: PairwiseLinks::Relay {
                relay_url: RELAY.into()
            },
        }))
    );
}

#[test]
fn a_key_package_or_welcome_also_goes_nearby_when_reachable() {
    for payload in [chat_key_package(), chat_welcome()] {
        assert_eq!(
            links(&item(Kind::Pairwise, &ID, payload)),
            PairwiseLinks::RelayAndNearbyIfReachable {
                relay_url: RELAY.into()
            }
        );
    }
}

#[test]
fn local_only_wins_over_a_valid_relay_and_a_chat_opener() {
    for payload in [chat_message(), chat_key_package()] {
        let mut local = item(Kind::Pairwise, &ID, payload);
        local.local_only = true;
        assert_eq!(links(&local), PairwiseLinks::NearbyOnly);
        local.relay_url = "not a url".into();
        assert_eq!(links(&local), PairwiseLinks::NearbyOnly);
    }
}

#[test]
fn a_chat_opener_with_an_unusable_relay_still_goes_nearby() {
    let mut opener = item(Kind::Pairwise, &ID, chat_welcome());
    opener.relay_url = "https://relay.example/ws".into();
    assert_eq!(links(&opener), PairwiseLinks::NearbyIfReachable);
}

#[test]
fn a_chat_message_with_an_unusable_relay_is_unroutable() {
    for url in [
        "",
        "https://relay.example/ws",
        "wss://",
        "wss://user@relay.example",
        "wss://relay .example",
    ] {
        let mut message = item(Kind::Pairwise, &ID, chat_message());
        message.relay_url = url.into();
        assert_eq!(route(&message), Err(Unroutable::RelayUrl), "{url}");
    }
}

#[test]
fn plain_ws_relays_serve_pairwise_mail() {
    let mut message = item(Kind::Pairwise, &ID, chat_message());
    message.relay_url = "ws://127.0.0.1:8080/ws".into();
    assert_eq!(
        links(&message),
        PairwiseLinks::Relay {
            relay_url: "ws://127.0.0.1:8080/ws".into()
        }
    );
}

#[test]
fn a_payload_that_is_not_an_envelope_routes_as_a_plain_message() {
    assert_eq!(
        links(&item(Kind::Pairwise, &ID, vec![0xFF, 0xFF])),
        PairwiseLinks::Relay {
            relay_url: RELAY.into()
        }
    );
}

#[test]
fn malformed_pairwise_items_are_unroutable() {
    assert_eq!(
        route(&item(Kind::Pairwise, &[1; 31], chat_message())),
        Err(Unroutable::Destination {
            expected: 32,
            actual: 31
        })
    );
    assert_eq!(
        route(&item(Kind::Pairwise, &ID, Vec::new())),
        Err(Unroutable::EmptyPayload)
    );
}

#[test]
fn kind_is_checked_before_destination_and_destination_before_payload() {
    let mut unknown = item(Kind::Pairwise, &[], Vec::new());
    unknown.kind = 99;
    assert_eq!(route(&unknown), Err(Unroutable::Kind(99)));
    assert!(matches!(
        route(&item(Kind::Pairwise, &[], Vec::new())),
        Err(Unroutable::Destination { .. })
    ));
    assert!(matches!(
        route(&item(Kind::GroupJoinRequest, &[], Vec::new())),
        Err(Unroutable::NoTransport(_))
    ));
}

#[test]
fn payload_is_checked_before_the_relay_url() {
    let mut empty = item(Kind::Pairwise, &ID, Vec::new());
    empty.relay_url = String::new();
    assert_eq!(route(&empty), Err(Unroutable::EmptyPayload));
}

#[test]
fn an_invite_envelope_goes_to_the_mailbox_derived_from_its_key() {
    let expected_address =
        pigeon_core::mailbox_address(&pigeon_core::SigningPublicKey::from_bytes(&key()).unwrap());
    for kind in [
        Kind::GroupInviteRequest,
        Kind::GroupInviteReply,
        Kind::GroupInviteMaterial,
    ] {
        let mut invite = item(kind, &key(), vec![4; 20]);
        invite.relay_url = "https://relay.example".into();
        assert_eq!(
            route(&invite),
            Ok(Action::InvitePublish {
                relay_url: "https://relay.example".into(),
                address: expected_address,
                ciphertext: vec![4; 20],
            })
        );
    }
}

#[test]
fn malformed_invite_envelopes_are_unroutable() {
    let kind = Kind::GroupInviteRequest;
    assert_eq!(
        route(&item(kind, &ID, vec![4])),
        Err(Unroutable::Destination {
            expected: pigeon_core::SIGNING_PUBLIC_KEY_BYTES,
            actual: 32
        })
    );
    assert_eq!(
        route(&item(kind, &key(), Vec::new())),
        Err(Unroutable::EmptyPayload)
    );
    let mut plain = item(kind, &key(), vec![4]);
    plain.relay_url = "ws://relay.example/ws".into();
    assert_eq!(route(&plain), Err(Unroutable::RelayUrl));
}

#[test]
fn a_welcome_fetch_names_its_locator_and_tls_relay() {
    assert_eq!(
        route(&item(Kind::GroupWelcomeFetch, &ID, vec![1])),
        Ok(Action::WelcomeFetch {
            relay_url: RELAY.into(),
            locator: ID,
        })
    );
    assert!(route(&item(Kind::GroupWelcomeFetch, &ID, Vec::new())).is_ok());
}

#[test]
fn malformed_welcome_fetches_are_unroutable() {
    assert!(matches!(
        route(&item(Kind::GroupWelcomeFetch, &[6; 33], vec![1])),
        Err(Unroutable::Destination { actual: 33, .. })
    ));
    for url in [
        "ws://relay.example/ws",
        "http://relay.example",
        "wss://user:pw@relay.example",
        "wss://relay.example/ws#frag",
        "wss://:443/ws",
        "relay.example",
    ] {
        let mut fetch = item(Kind::GroupWelcomeFetch, &ID, vec![1]);
        fetch.relay_url = url.into();
        assert_eq!(route(&fetch), Err(Unroutable::RelayUrl), "{url}");
    }
}
