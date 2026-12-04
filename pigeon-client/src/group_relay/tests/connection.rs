// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::super::connection::{Connection, Operation, Resync, Step};
use super::super::wire::{Entry, ServerFrame};
use super::*;

fn connection() -> Connection {
    Connection::new(target(1, 11, 1, 1), true)
}

fn connected(effects: Vec<Effect>) -> Connection {
    let mut connection = connection();
    connection.sync(None, effects);
    connection.connected();
    connection
}

fn entries(sequences: &[u64]) -> ServerFrame {
    ServerFrame::Entries {
        entries: sequences
            .iter()
            .map(|sequence| Entry {
                sequence: *sequence,
                ciphertext: vec![1],
                timestamp: 0,
            })
            .collect(),
    }
}

/// Applies a page the way the session does: each entry in order, stopping at
/// the first the core cannot apply yet.
fn apply(connection: &mut Connection, step: Step, core_applies: impl Fn(u64) -> bool) -> bool {
    let Step::Apply(entries) = step else {
        panic!("expected entries to apply, got {step:?}");
    };
    let last = entries.last().map(|entry| entry.sequence);
    if entries.iter().all(|entry| core_applies(entry.sequence)) {
        connection.applied(last);
        true
    } else {
        false
    }
}

#[test]
fn nothing_is_sent_before_authentication() {
    let mut connection = connection();
    connection.sync(None, vec![append("a")]);
    assert_eq!(connection.next(), None);
}

#[test]
fn a_new_session_fetches_after_queued_work_and_one_request_is_in_flight() {
    let mut connection = connected(vec![append("a")]);
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    assert_eq!(connection.next(), None);
    let step = connection
        .on_frame(ServerFrame::Appended { sequence: 1 })
        .unwrap();
    assert_eq!(step, Step::Delivered(append("a")));
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
}

#[test]
fn the_cursor_advances_only_after_the_core_applied_every_entry() {
    let mut connection = connected(Vec::new());
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    let step = connection.on_frame(entries(&[4, 5, 6])).unwrap();
    assert!(!apply(&mut connection, step, |sequence| sequence != 5));
    assert_eq!(connection.next(), None, "no advance after a failed apply");

    connection.disconnected();
    connection.connected();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    let step = connection.on_frame(entries(&[4, 5, 6])).unwrap();
    assert!(apply(&mut connection, step, |_| true));
    assert_eq!(connection.next(), Some(Operation::Advance(6)));
    assert_eq!(connection.on_frame(ServerFrame::Ok), Ok(Step::Nothing));
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert_eq!(
        connection.on_frame(entries(&[])),
        Ok(Step::Apply(Vec::new()))
    );
    connection.applied(None);
    assert_eq!(connection.next(), None, "an empty page ends the fetch");
}

#[test]
fn a_reconnect_resends_the_request_in_flight_and_then_fetches_from_the_relay_cursor() {
    let mut connection = connected(vec![append("a"), append("b")]);
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    connection.disconnected();
    assert_eq!(connection.next(), None);
    connection.connected();
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    connection
        .on_frame(ServerFrame::Appended { sequence: 1 })
        .unwrap();
    assert_eq!(connection.next(), Some(Operation::Effect(append("b"))));
    connection
        .on_frame(ServerFrame::Appended { sequence: 2 })
        .unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert_eq!(
        Operation::FetchMessages.frame(),
        super::super::wire::ClientFrame::Fetch { after_cursor: 0 }
    );
}

#[test]
fn an_effect_the_core_did_not_acknowledge_is_sent_again_on_the_next_session() {
    let mut connection = connected(vec![append("a")]);
    connection.next();
    let Ok(Step::Delivered(effect)) = connection.on_frame(ServerFrame::Appended { sequence: 1 })
    else {
        panic!("appended did not deliver the append");
    };
    connection.restore(effect);
    connection.disconnected();
    connection.connected();
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
}

#[test]
fn a_wake_fetches_once_the_queue_is_empty() {
    let mut connection = connected(Vec::new());
    connection.next();
    connection.on_frame(entries(&[])).unwrap();
    connection.sync(None, vec![append("a")]);
    assert_eq!(connection.on_frame(ServerFrame::Wake), Ok(Step::Nothing));
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    connection
        .on_frame(ServerFrame::Appended { sequence: 1 })
        .unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[])).unwrap();
    assert_eq!(connection.next(), None);
}

#[test]
fn a_reconcile_drops_effects_the_core_forgot_and_adds_new_ones_once() {
    let mut connection = connection();
    connection.sync(None, vec![append("a"), append("b")]);
    connection.sync(None, vec![append("b"), append("c"), append("c")]);
    connection.connected();
    let mut sent = Vec::new();
    while let Some(Operation::Effect(effect)) = connection.next() {
        sent.push(effect.id.clone());
        connection
            .on_frame(ServerFrame::Appended { sequence: 1 })
            .unwrap();
    }
    assert_eq!(sent, ["b", "c"]);
}

#[test]
fn a_registration_runs_before_authentication_and_returns_to_the_queue_if_the_session_fails() {
    let mut connection = connection();
    connection.sync(None, vec![append("a"), register("r", 11)]);
    assert_eq!(connection.take_registration(), Some(register("r", 11)));
    connection.disconnected();
    assert_eq!(connection.take_registration(), Some(register("r", 11)));
    connection.connected();
    connection.registered();
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
}

#[test]
fn a_registration_for_an_authenticated_session_starts_a_new_handshake() {
    let mut connection = connected(Vec::new());
    assert_eq!(connection.sync(None, vec![append("a")]), Resync::No);
    assert_eq!(
        connection.sync(None, vec![append("a"), register("r", 11)]),
        Resync::Handshake
    );
    connection.disconnected();
    assert_eq!(connection.take_registration(), Some(register("r", 11)));
}

#[test]
fn a_kept_connection_confirms_its_authorization_again_and_a_replacement_waits_until_kept() {
    let mut replacement = Connection::new(target(1, 21, 1, 7), false);
    assert!(!replacement.needs_confirmation());
    replacement.sync(Some(target(1, 21, 1, 7)), Vec::new());
    assert!(replacement.needs_confirmation());
    replacement.confirmed();
    assert!(!replacement.needs_confirmation());

    let mut connection = connection();
    assert!(connection.needs_confirmation());
    connection.confirmed();
    connection.sync(Some(target(1, 11, 1, 1)), Vec::new());
    assert!(
        !connection.needs_confirmation(),
        "confirmed once per connection"
    );
}

#[test]
fn a_frame_for_a_request_not_in_flight_ends_the_session() {
    let mut connection = connected(Vec::new());
    assert!(connection.on_frame(entries(&[1])).is_err());
    assert!(connection.on_frame(ServerFrame::Ok).is_err());
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert!(connection
        .on_frame(ServerFrame::Appended { sequence: 1 })
        .is_err());
    assert!(connection.on_frame(ServerFrame::Ok).is_err());
    assert!(connection
        .on_frame(ServerFrame::Error {
            message: "group operation rejected".into()
        })
        .is_err());
    connection.disconnected();
    connection.connected();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    assert_eq!(
        connection.on_frame(entries(&[])),
        Ok(Step::Apply(Vec::new()))
    );
}

#[test]
fn handshake_frames_after_authentication_are_ignored() {
    let mut connection = connected(Vec::new());
    for frame in [
        ServerFrame::Registered,
        ServerFrame::Challenge { nonce: [1; 32] },
        ServerFrame::RegistrationChallenge {
            nonce: [1; 32],
            difficulty: 1,
        },
    ] {
        assert_eq!(connection.on_frame(frame), Ok(Step::Nothing));
    }
}
