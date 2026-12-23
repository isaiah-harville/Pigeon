// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashMap;

use pigeon_core::wire_proto as proto;

use super::super::Fetch;
use super::super::plan::{Control, EffectAction, Opening, Pending, Plan, View, endpoint, plan};
use super::super::wire::ClientFrame;
use super::*;

fn open(targets: &[Target]) -> HashMap<[u8; 32], Target> {
    targets
        .iter()
        .map(|target| (target.coordination_id, target.clone()))
        .collect()
}

fn opened(plan: &Plan) -> Vec<(u8, bool)> {
    plan.open
        .iter()
        .map(
            |Opening {
                 target,
                 confirms_authorization,
             }| { (target.coordination_id[0], *confirms_authorization) },
        )
        .collect()
}

fn effect_ids(plan: &Plan, coordination_id: u8) -> Vec<&str> {
    plan.effects[&[coordination_id; 32]]
        .iter()
        .map(|effect| effect.id.as_str())
        .collect()
}

#[test]
fn each_active_group_gets_one_connection_that_confirms_its_authorization() {
    let view = View {
        groups: vec![group(1, 11, 1, 1), group(2, 12, 2, 2)],
        pending: Vec::new(),
    };
    let plan = plan(&view, &HashMap::new());
    assert_eq!(opened(&plan), [(11, true), (12, true)]);
    assert!(plan.close.is_empty() && plan.keep.is_empty());
    assert_eq!(plan.effects.len(), 2);
}

#[test]
fn a_group_this_device_cannot_authenticate_to_gets_no_connection() {
    let dissolved = proto::GroupState {
        dissolved: true,
        ..group(1, 11, 1, 1)
    };
    let no_key = proto::GroupState {
        capability_public_key: Vec::new(),
        ..group(2, 12, 2, 2)
    };
    let short_capability = proto::GroupState {
        capability_id: vec![3; 31],
        ..group(3, 13, 3, 3)
    };
    let plain_ws = proto::GroupState {
        relay_url: "ws://relay.example/ws".into(),
        ..group(4, 14, 4, 4)
    };
    let view = View {
        groups: vec![dissolved, no_key, short_capability, plain_ws],
        pending: Vec::new(),
    };
    assert_eq!(plan(&view, &HashMap::new()), Plan::default());
}

#[test]
fn a_connection_with_no_active_group_and_no_pending_work_closes() {
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: Vec::new(),
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1), target(2, 12, 2, 2)]));
    assert_eq!(plan.close, [[12; 32]]);
    assert_eq!(plan.keep, [target(1, 11, 1, 1)]);
    assert!(plan.open.is_empty());
    assert!(!plan.effects.contains_key(&[12; 32]));
}

#[test]
fn pending_work_keeps_a_connection_open_after_its_group_dissolves() {
    let dissolved = proto::GroupState {
        dissolved: true,
        ..group(1, 11, 1, 1)
    };
    let view = View {
        groups: vec![dissolved],
        pending: vec![pending_append("last words", 11)],
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1)]));
    assert!(plan.close.is_empty() && plan.open.is_empty() && plan.keep.is_empty());
    assert_eq!(effect_ids(&plan, 11), ["last words"]);
}

#[test]
fn a_changed_capability_or_relay_reopens_the_connection() {
    let moved = proto::GroupState {
        relay_url: "wss://other.example".into(),
        ..group(2, 12, 2, 2)
    };
    let view = View {
        groups: vec![group(1, 11, 1, 9), moved],
        pending: Vec::new(),
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1), target(2, 12, 2, 2)]));
    assert_eq!(plan.close, [[11; 32], [12; 32]]);
    assert_eq!(opened(&plan), [(11, true), (12, true)]);
    assert_eq!(plan.open[0].target.capability_id, [9; 32]);
    assert_eq!(plan.open[1].target.endpoint, "wss://other.example/group/ws");
}

#[test]
fn a_registration_on_a_new_coordination_id_opens_a_replacement_connection() {
    let mut moved = registration(21, vec![capability(5, 5), capability(1, 7)]);
    moved.authorization_generation = 4;
    let mut source = group(1, 11, 1, 1);
    source.coordinator_sequence = 9;
    let view = View {
        groups: vec![source.clone()],
        pending: vec![
            pending_registration("move", "https://new.example/x?y", moved),
            pending_append("after the move", 21),
        ],
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1)]));
    assert_eq!(opened(&plan), [(21, false)]);
    let replacement = &plan.open[0].target;
    assert_eq!(replacement.group_id, [1; 32]);
    assert_eq!(replacement.capability_id, [7; 32]);
    assert_eq!(replacement.capability_public_key, vec![1; 1952]);
    assert_eq!(replacement.relay_url, "https://new.example/x?y");
    assert_eq!(replacement.endpoint, "wss://new.example/group/ws");
    assert_eq!(
        replacement.coordinator_sequence, 0,
        "the new coordination id's coordinator log is read from its start"
    );
    assert_eq!(effect_ids(&plan, 21), ["move", "after the move"]);
    assert_eq!(plan.keep, [Target::of(&source).unwrap()]);
}

#[test]
fn a_registration_no_local_key_signs_or_on_a_bad_relay_opens_nothing() {
    let foreign = registration(21, vec![capability(5, 5)]);
    let ours = registration(22, vec![capability(1, 7)]);
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: vec![
            pending_registration("foreign", RELAY, foreign),
            pending_registration("plain", "ws://relay.example", ours),
        ],
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1)]));
    assert!(plan.open.is_empty());
    assert_eq!(plan.effects.keys().collect::<Vec<_>>(), [&[11; 32]]);
}

#[test]
fn a_registration_for_the_groups_own_coordination_id_goes_to_its_connection() {
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: vec![pending_registration(
            "create",
            RELAY,
            registration(11, vec![capability(1, 1)]),
        )],
    };
    let plan = plan(&view, &HashMap::new());
    assert_eq!(opened(&plan), [(11, true)]);
    assert_eq!(effect_ids(&plan, 11), ["create"]);
}

#[test]
fn every_group_relay_item_but_unframed_controls_is_queued_in_core_order() {
    let control = |kind: proto::GroupRelayControlKind| proto::GroupRelayControl {
        version: 2,
        coordination_id: vec![11; 32],
        kind: kind as i32,
        expected_generation: 3,
        new_generation: 4,
        permanent_controller_public_key: vec![7; 1952],
        capabilities: vec![capability(1, 1)],
        ..Default::default()
    };
    let pending = |item: &str, action: Action| {
        Pending::of(item.into(), proto::OutboundDelivery::Unspecified, action).unwrap()
    };
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: vec![
            pending_append("a", 11),
            pending(
                "submit",
                Action::CoordinatorSubmit {
                    coordination_id: [11; 32],
                    claimed_base_epoch: 1,
                    candidate: vec![1],
                },
            ),
            pending(
                "deposit",
                Action::WelcomeDeposit {
                    coordination_id: [11; 32],
                    locator: [2; 32],
                    welcome: vec![1],
                    readers: 1,
                },
            ),
            pending(
                "grant",
                Action::GroupControl(control(proto::GroupRelayControlKind::Grant)),
            ),
            pending(
                "replace",
                Action::GroupControl(control(proto::GroupRelayControlKind::ReplaceAll)),
            ),
            pending(
                "revoke",
                Action::GroupControl(control(proto::GroupRelayControlKind::RevokeAll)),
            ),
            pending_append("b", 11),
        ],
    };
    let plan = plan(&view, &HashMap::new());
    assert_eq!(
        effect_ids(&plan, 11),
        ["a", "submit", "deposit", "replace", "revoke", "b"]
    );
    assert_eq!(
        plan.effects[&[11; 32]][1].action,
        EffectAction::Submit {
            claimed_base_epoch: 1,
            candidate: vec![1]
        }
    );
    assert_eq!(
        plan.effects[&[11; 32]][2].action,
        EffectAction::DepositWelcome {
            locator: [2; 32],
            welcome: vec![1],
            readers: 1,
        }
    );
    assert_eq!(
        plan.effects[&[11; 32]][4].action,
        EffectAction::Control(Control::Revoke {
            expected_generation: 3
        })
    );
}

#[test]
fn a_welcome_deposit_alone_keeps_a_connection_open_and_is_queued() {
    let view = View {
        groups: Vec::new(),
        pending: vec![
            Pending::of(
                "deposit".into(),
                proto::OutboundDelivery::Unspecified,
                Action::WelcomeDeposit {
                    coordination_id: [11; 32],
                    locator: [2; 32],
                    welcome: vec![1],
                    readers: 1,
                },
            )
            .unwrap(),
        ],
    };
    let plan = plan(&view, &open(&[target(1, 11, 1, 1)]));
    assert!(plan.close.is_empty());
    assert_eq!(effect_ids(&plan, 11), ["deposit"]);
}

#[test]
fn the_cores_coordinator_fetch_reads_after_the_groups_sequence_when_it_is_sent() {
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: vec![
            Pending::of(
                "fetch".into(),
                proto::OutboundDelivery::Unspecified,
                Action::CoordinatorFetch {
                    coordination_id: [11; 32],
                    group_id: [1; 32],
                    from_epoch: 1,
                    through_epoch: 2,
                },
            )
            .unwrap(),
        ],
    };
    let plan = plan(&view, &HashMap::new());
    let effect = &plan.effects[&[11; 32]][0];
    assert_eq!(effect.action, EffectAction::FetchCoordinator);
    assert_eq!(
        effect.action.frame(4, false),
        ClientFrame::CoordinatorFetch { after_sequence: 4 }
    );
}

#[test]
fn items_for_other_transports_are_not_group_relay_items() {
    let fetch = Action::WelcomeFetch {
        relay_url: RELAY.into(),
        locator: [1; 32],
    };
    assert_eq!(
        Pending::of(
            "fetch".into(),
            proto::OutboundDelivery::Unspecified,
            fetch.clone()
        ),
        None
    );
    assert_eq!(
        Fetch::of("fetch".into(), &fetch),
        Some(Fetch {
            item_id: "fetch".into(),
            relay_url: RELAY.into(),
            endpoint: "wss://relay.example/group/ws".into(),
            locator: [1; 32],
        })
    );
}

#[test]
fn the_endpoint_is_the_relay_host_over_tls_at_the_group_path() {
    for (url, expected) in [
        (
            "wss://relay.example/ws",
            Some("wss://relay.example/group/ws"),
        ),
        (
            "https://relay.example:8443",
            Some("wss://relay.example:8443/group/ws"),
        ),
        (
            "HTTPS://relay.example/a?b=c",
            Some("wss://relay.example/group/ws"),
        ),
        ("ws://relay.example/ws", None),
        ("http://relay.example", None),
        ("wss://user@relay.example", None),
        ("wss://relay.example/#x", None),
        ("wss:///ws", None),
        ("wss://:443", None),
        ("relay.example", None),
        ("wss://relay example", None),
    ] {
        assert_eq!(endpoint(url).as_deref(), expected, "{url}");
    }
}

#[test]
fn a_mailbox_the_group_left_stays_open_to_read() {
    let before = target(1, 11, 1, 1);
    let mut moved = group(1, 21, 1, 2);
    moved.former_mailboxes.push(proto::FormerGroupMailbox {
        coordination_id: vec![11; 32],
        relay_url: RELAY.into(),
        capability_id: vec![1; 32],
        until_ms: 1,
    });
    let view = View {
        groups: vec![moved],
        pending: Vec::new(),
    };
    let kept = plan(&view, &open(std::slice::from_ref(&before)));
    assert_eq!(opened(&kept), [(21, true)]);
    assert!(kept.close.is_empty());
    let former = Target {
        is_former: true,
        coordinator_sequence: 0,
        ..before
    };
    assert_eq!(kept.keep, [former]);

    let restarted = plan(&view, &HashMap::new());
    assert_eq!(opened(&restarted), [(21, true), (11, false)]);
}
