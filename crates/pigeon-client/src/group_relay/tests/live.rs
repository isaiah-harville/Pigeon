// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Quiet and live group items (ADR 0014) on protocol 9 and 10 sessions.

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use proto::OutboundDelivery as Delivery;

use super::super::connection::{Access, Connection, Operation, Step};
use super::super::plan::{plan, View};
use super::super::wire::{ClientFrame, Entry, ServerFrame};
use super::*;

fn item(id: &str, delivery: Delivery) -> Effect {
    Effect {
        id: id.into(),
        action: EffectAction::Append {
            ciphertext: id.as_bytes().to_vec(),
            delivery,
        },
    }
}

fn session(protocol: u32, effects: Vec<Effect>) -> Connection {
    let mut connection = Connection::new(target(1, 11, 1, 1), true);
    connection.negotiated(protocol);
    connection.connected(Access::Full);
    connection.sync(None, effects);
    connection
}

fn ids(effects: Vec<Effect>) -> Vec<String> {
    effects.into_iter().map(|effect| effect.id).collect()
}

#[test]
fn a_live_item_synced_before_the_session_is_ready_is_retired_unsent() {
    let mut connection = Connection::new(target(1, 11, 1, 1), true);
    connection.sync(None, vec![item("typing", Delivery::Live)]);
    assert_eq!(ids(connection.take_retired()), ["typing"]);
    connection.negotiated(10);
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
}

#[test]
fn a_live_item_goes_out_once_as_a_signal_on_protocol_10() {
    let typing = item("typing", Delivery::Live);
    let mut connection = session(10, vec![typing.clone()]);
    let operation = connection.next().unwrap();
    assert_eq!(operation, Operation::Effect(typing.clone()));
    assert_eq!(
        connection.frame(&operation),
        ClientFrame::Signal {
            ciphertext: B64.encode("typing")
        }
    );
    assert_eq!(
        connection.on_frame(ServerFrame::Ok).unwrap(),
        Step::Delivered(typing.clone())
    );
    connection.sync(None, vec![typing]);
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
}

#[test]
fn a_live_item_on_protocol_9_is_retired_without_a_frame() {
    let text = item("text", Delivery::Unspecified);
    let mut connection = session(9, vec![item("typing", Delivery::Live), text.clone()]);
    assert_eq!(connection.next(), Some(Operation::Effect(text)));
    assert_eq!(ids(connection.take_retired()), ["typing"]);
}

#[test]
fn a_refused_signal_retires_the_item_and_keeps_the_session() {
    let typing = item("typing", Delivery::Live);
    let mut connection = session(10, vec![typing.clone()]);
    connection.next();
    let refused = ServerFrame::Error {
        message: "signal rate exceeded".into(),
    };
    assert_eq!(connection.on_frame(refused), Ok(Step::Delivered(typing)));
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
}

#[test]
fn live_items_in_flight_or_queued_when_the_session_ends_are_retired() {
    let mut connection = session(
        10,
        vec![
            item("first", Delivery::Live),
            item("second", Delivery::Live),
        ],
    );
    connection.next();
    connection.disconnected();
    assert_eq!(ids(connection.take_retired()), ["first", "second"]);
    connection.sync(
        None,
        vec![
            item("first", Delivery::Live),
            item("second", Delivery::Live),
        ],
    );
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert!(connection.take_retired().is_empty());
}

#[test]
fn a_quiet_item_appends_quietly_on_protocol_10_and_plainly_on_9() {
    let receipt = item("receipt", Delivery::Quiet);
    let mut current = session(10, vec![receipt.clone()]);
    let operation = current.next().unwrap();
    assert_eq!(
        current.frame(&operation),
        ClientFrame::Append {
            ciphertext: B64.encode("receipt"),
            quiet: Some(true),
        }
    );
    let mut older = session(9, vec![receipt]);
    let operation = older.next().unwrap();
    assert_eq!(
        older.frame(&operation),
        ClientFrame::Append {
            ciphertext: B64.encode("receipt"),
            quiet: None,
        }
    );
}

#[test]
fn an_inbound_signal_is_handed_over_only_once_the_backlog_is_read() {
    let mut connection = session(10, Vec::new());
    let signal = || ServerFrame::Signal {
        ciphertext: vec![4, 2],
    };
    let empty = || ServerFrame::Entries {
        entries: Vec::new(),
    };
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert_eq!(connection.on_frame(signal()), Ok(Step::Nothing));
    assert!(matches!(connection.on_frame(empty()), Ok(Step::Apply(_))));
    connection.applied(None);

    assert!(matches!(
        connection.next(),
        Some(Operation::FetchCoordinator(_))
    ));
    assert_eq!(connection.on_frame(signal()), Ok(Step::Signal(vec![4, 2])));

    assert!(
        connection.take_held_signals().is_empty(),
        "a signal during a new session's backlog is dropped"
    );
}

#[test]
fn a_signal_that_overtakes_new_entries_waits_for_them() {
    let mut connection = session(10, Vec::new());
    let entries = |entries| ServerFrame::Entries { entries };
    connection.next();
    connection.on_frame(entries(Vec::new())).unwrap();
    connection.applied(None);
    connection.next();
    connection
        .on_frame(ServerFrame::CoordinatorCandidates {
            candidates: Vec::new(),
        })
        .unwrap();

    connection.on_frame(ServerFrame::Wake).unwrap();
    let typing = ServerFrame::Signal {
        ciphertext: vec![4, 2],
    };
    assert_eq!(connection.on_frame(typing), Ok(Step::Nothing));
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    let entry = Entry {
        sequence: 1,
        ciphertext: vec![7],
        timestamp: 0,
    };
    assert!(matches!(
        connection.on_frame(entries(vec![entry])),
        Ok(Step::Apply(_))
    ));
    connection.applied(Some(1));
    assert!(
        connection.take_held_signals().is_empty(),
        "there may be more"
    );

    assert_eq!(connection.next(), Some(Operation::Advance(1)));
    connection.on_frame(ServerFrame::Ok).unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(Vec::new())).unwrap();
    connection.applied(None);
    assert_eq!(connection.take_held_signals(), [vec![4, 2]]);
}

#[test]
fn pending_appends_carry_the_core_items_delivery() {
    let quiet = Pending::of(
        "receipt".into(),
        Delivery::Quiet,
        Action::GroupAppend {
            coordination_id: [11; 32],
            ciphertext: vec![1],
        },
    )
    .unwrap();
    let view = View {
        groups: vec![group(1, 11, 1, 1)],
        pending: vec![quiet],
    };
    let plan = plan(&view, &HashMap::new());
    assert_eq!(
        plan.effects[&[11; 32]][0].action,
        EffectAction::Append {
            ciphertext: vec![1],
            delivery: Delivery::Quiet
        }
    );
}
