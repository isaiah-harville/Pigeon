// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::super::connection::{Access, Connection, Operation, Resync, Step};
use super::super::wire::{Candidate, Entry, Receipt, ServerFrame};
use super::*;

pub(super) fn connection() -> Connection {
    Connection::new(target(1, 11, 1, 1), true)
}

fn connected(effects: Vec<Effect>) -> Connection {
    let mut connection = connection();
    connection.sync(None, effects);
    connection.connected(Access::Full);
    connection
}

pub(super) fn entries(sequences: &[u64]) -> ServerFrame {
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

fn receipt(sequence: u64) -> Receipt {
    Receipt {
        coordination_id: [11; 32],
        sequence,
        prior_receipt_hash: [0; 32],
        claimed_base_epoch: 1,
        entry_hash: [0; 32],
        signature: Vec::new(),
    }
}

pub(super) fn candidates(sequences: &[u64]) -> ServerFrame {
    ServerFrame::CoordinatorCandidates {
        candidates: sequences
            .iter()
            .map(|sequence| Candidate {
                receipt: receipt(*sequence),
                candidate: vec![1],
                timestamp: 0,
            })
            .collect(),
    }
}

fn submit(item: &str) -> Effect {
    Effect {
        id: item.into(),
        action: EffectAction::Submit {
            claimed_base_epoch: 1,
            candidate: item.as_bytes().to_vec(),
        },
    }
}

/// Answers the coordinator fetch in flight with an empty page.
fn no_candidates(connection: &mut Connection, after: u64) {
    assert_eq!(connection.next(), Some(Operation::FetchCoordinator(after)));
    let step = connection.on_frame(candidates(&[])).unwrap();
    assert_eq!(
        step,
        Step::Candidates {
            after,
            candidates: Vec::new(),
            fetch: None
        }
    );
    connection.candidates_applied(None);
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
    assert_eq!(
        connection.next(),
        Some(Operation::FetchCoordinator(0)),
        "no advance after a failed apply"
    );

    connection.disconnected();
    connection.connected(Access::Full);
    no_candidates(&mut connection, 0);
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
    no_candidates(&mut connection, 0);
    assert_eq!(connection.next(), None, "an empty page ends the fetch");
}

#[test]
fn a_reconnect_resends_the_request_in_flight_and_then_fetches_from_the_relay_cursor() {
    let mut connection = connected(vec![append("a"), append("b")]);
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    connection.disconnected();
    assert_eq!(connection.next(), None);
    connection.connected(Access::Full);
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
        Operation::FetchMessages.frame(0, false),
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
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
}

#[test]
fn a_wake_fetches_messages_and_coordinator_candidates_once_the_queue_is_empty() {
    let mut connection = connected(Vec::new());
    connection.next();
    connection.on_frame(entries(&[])).unwrap();
    no_candidates(&mut connection, 0);
    connection.sync(None, vec![append("a")]);
    assert_eq!(connection.on_frame(ServerFrame::Wake), Ok(Step::Nothing));
    assert_eq!(connection.next(), Some(Operation::Effect(append("a"))));
    connection
        .on_frame(ServerFrame::Appended { sequence: 1 })
        .unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[])).unwrap();
    no_candidates(&mut connection, 0);
    assert_eq!(connection.next(), None);
}

#[test]
fn coordinator_fetches_read_after_the_groups_sequence_then_after_each_page() {
    let mut target = target(1, 11, 1, 1);
    target.coordinator_sequence = 5;
    let mut connection = Connection::new(target, true);
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
    connection.on_frame(entries(&[])).unwrap();
    assert_eq!(connection.next(), Some(Operation::FetchCoordinator(5)));
    let Ok(Step::Candidates {
        after: 5,
        candidates: page,
        fetch: None,
    }) = connection.on_frame(candidates(&[6, 7]))
    else {
        panic!("candidates did not answer the coordinator fetch");
    };
    assert_eq!(page.len(), 2);
    connection.candidates_applied(Some(7));
    no_candidates(&mut connection, 7);
    assert_eq!(connection.next(), None);
}

#[test]
fn the_cores_coordinator_fetch_is_answered_with_the_page_it_read() {
    let fetch = Effect {
        id: "fetch".into(),
        action: EffectAction::FetchCoordinator,
    };
    let mut connection = connected(vec![fetch.clone()]);
    assert_eq!(connection.next(), Some(Operation::Effect(fetch.clone())));
    assert_eq!(
        connection.on_frame(candidates(&[3])),
        Ok(Step::Candidates {
            after: 0,
            candidates: match candidates(&[3]) {
                ServerFrame::CoordinatorCandidates { candidates } => candidates,
                _ => unreachable!(),
            },
            fetch: Some(fetch),
        })
    );
}

#[test]
fn a_submission_is_answered_by_its_receipt_and_sent_again_if_the_core_refused_it() {
    let mut connection = connected(vec![submit("s")]);
    assert_eq!(connection.next(), Some(Operation::Effect(submit("s"))));
    let step = connection.on_frame(ServerFrame::CoordinatorReceipt {
        receipt: receipt(2),
    });
    assert_eq!(
        step,
        Ok(Step::Receipt {
            effect: submit("s"),
            receipt: receipt(2)
        })
    );
    connection.restore(submit("s"));
    connection.disconnected();
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::Effect(submit("s"))));
}

#[test]
fn coordinator_answers_to_requests_not_in_flight_reconnect() {
    let mut connection = connected(vec![append("a")]);
    connection.next();
    assert!(
        connection
            .on_frame(ServerFrame::CoordinatorReceipt {
                receipt: receipt(2)
            })
            .is_err()
    );
    assert!(connection.on_frame(candidates(&[2])).is_err());
    assert_eq!(
        connection.on_frame(ServerFrame::Appended { sequence: 1 }),
        Ok(Step::Delivered(append("a"))),
        "the request in flight is still the append"
    );
}

#[test]
fn a_reconcile_drops_effects_the_core_forgot_and_adds_new_ones_once() {
    let mut connection = connection();
    connection.sync(None, vec![append("a"), append("b")]);
    connection.sync(None, vec![append("b"), append("c"), append("c")]);
    connection.connected(Access::Full);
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
    connection.connected(Access::Full);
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
    assert!(
        connection
            .on_frame(ServerFrame::Appended { sequence: 1 })
            .is_err()
    );
    assert!(connection.on_frame(ServerFrame::Ok).is_err());
    assert!(
        connection
            .on_frame(ServerFrame::Error {
                message: "group operation rejected".into()
            })
            .is_err()
    );
    connection.disconnected();
    connection.connected(Access::Full);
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

fn deposit(item: &str, locator: u8) -> Effect {
    Effect {
        id: item.into(),
        action: EffectAction::DepositWelcome {
            locator: [locator; 32],
            welcome: vec![1, 2, 3],
            readers: 13,
        },
    }
}

#[test]
fn a_welcome_deposit_is_delivered_when_the_relay_confirms_its_locator() {
    let mut connection = connected(vec![deposit("w", 7)]);
    assert_eq!(connection.next(), Some(Operation::Effect(deposit("w", 7))));
    let step = connection
        .on_frame(ServerFrame::WelcomeDeposited { locator: [7; 32] })
        .unwrap();
    assert_eq!(step, Step::Delivered(deposit("w", 7)));
}

#[test]
fn a_confirmation_for_another_locator_leaves_the_deposit_to_send_again() {
    let mut connection = connected(vec![deposit("w", 7)]);
    connection.next();
    assert!(
        connection
            .on_frame(ServerFrame::WelcomeDeposited { locator: [8; 32] })
            .is_err()
    );
    connection.disconnected();
    connection.connected(Access::Full);
    assert_eq!(connection.next(), Some(Operation::Effect(deposit("w", 7))));
}

#[test]
fn a_fetched_drop_on_an_authenticated_connection_is_unexpected() {
    let mut connection = connected(Vec::new());
    connection.next();
    for frame in [
        ServerFrame::WelcomeDrop {
            locator: [7; 32],
            welcome: vec![1],
        },
        ServerFrame::WelcomeMissing { locator: [7; 32] },
    ] {
        assert!(connection.on_frame(frame).is_err());
    }
}

#[test]
fn a_replaced_capability_reads_only_the_coordinator_log_and_holds_queued_effects() {
    let mut connection = connection();
    connection.sync(None, vec![append("a")]);
    connection.connected(Access::CatchUp);
    let from = connection.target.coordinator_sequence;
    assert_eq!(connection.next(), Some(Operation::FetchCoordinator(from)));
    let page = connection.on_frame(candidates(&[from + 1])).unwrap();
    assert!(matches!(page, Step::Candidates { fetch: None, .. }));
    connection.candidates_applied(Some(from + 1));
    assert_eq!(
        connection.next(),
        Some(Operation::FetchCoordinator(from + 1))
    );
    connection.on_frame(candidates(&[])).unwrap();
    assert_eq!(connection.next(), None, "no message fetch and no append");

    connection.disconnected();
    connection.connected(Access::Full);
    assert_eq!(
        connection.next(),
        Some(Operation::Effect(append("a"))),
        "the current capability's session sends what the catch-up held"
    );
}

#[test]
fn a_held_group_reads_its_order_again_before_anything_else_and_sends_nothing() {
    let mut connection = connection();
    let mut held = connection.target.clone();
    held.is_held = true;
    connection.sync(Some(held.clone()), vec![append("a")]);
    connection.connected(Access::Full);
    let from = held.coordinator_sequence;
    assert_eq!(connection.next(), Some(Operation::FetchCoordinator(from)));
    connection.on_frame(candidates(&[from + 1])).unwrap();
    connection.candidates_applied(Some(from + 1));
    connection.next();
    connection.on_frame(candidates(&[])).unwrap();
    assert_eq!(connection.next(), None, "no message fetch and no append");

    held.is_held = false;
    connection.sync(Some(held), Vec::new());
    assert_eq!(connection.next(), Some(Operation::FetchMessages));
}
