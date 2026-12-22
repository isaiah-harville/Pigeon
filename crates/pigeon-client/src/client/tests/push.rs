// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::relay::PushToken;

const A: &str = "wss://a.relay.example/ws";
const B: &str = "wss://b.relay.example/ws";

fn token(hex: &str) -> Option<PushToken> {
    Some(PushToken::parse(hex).unwrap())
}

#[test]
fn a_token_taken_back_is_owed_to_every_relay_until_each_confirms_also_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let mut bob = client(dir.path(), "Bob", A);
    bob.set_relays(vec![A.into(), B.into()]).unwrap();
    bob.set_push_token(token("a1")).unwrap();
    assert!(bob.relays_to_unregister().is_empty());
    bob.set_push_token(None).unwrap();
    drop(bob);

    let mut bob = reopen(dir.path());
    assert_eq!(bob.push_token(), None);
    assert_eq!(bob.relays_to_unregister(), [A, B]);
    bob.push_removed(A, "a1").unwrap();
    assert_eq!(bob.push_removals(A), [""; 0]);
    assert_eq!(bob.push_removals(B), ["a1"]);
}

#[test]
fn a_token_that_is_current_again_is_not_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut bob = client(dir.path(), "Bob", A);
    for hex in ["a1", "b2", "a1"] {
        bob.set_push_token(token(hex)).unwrap();
    }
    assert_eq!(bob.push_token(), token("a1"));
    assert_eq!(bob.push_removals(A), ["b2"]);
}

#[test]
fn a_dropped_relay_owes_only_the_token_it_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let mut bob = client(dir.path(), "Bob", A);
    bob.set_push_token(token("a1")).unwrap();
    bob.set_relays(vec![B.into()]).unwrap();
    assert_eq!(bob.push_removals(A), [""; 0], "it still wakes the device");

    bob.set_push_token(token("b2")).unwrap();
    assert_eq!(bob.push_removals(A), ["a1"]);
    bob.set_push_token(token("a1")).unwrap();
    assert_eq!(bob.push_removals(A), ["a1"], "A never saw b2");
    assert_eq!(bob.push_removals(B), ["b2"]);
}

#[test]
fn a_relay_left_without_an_answer_is_owed_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let mut bob = client(dir.path(), "Bob", A);
    bob.set_push_token(token("a1")).unwrap();
    bob.set_relays(vec![B.into()]).unwrap();
    assert_eq!(bob.take_back_push(A).unwrap().as_deref(), Some("a1"));
    assert_eq!(bob.take_back_push(A).unwrap(), None);
    drop(bob);
    let mut bob = reopen(dir.path());
    assert_eq!(bob.relays_to_unregister(), [A]);
    assert!(bob.relay_drained(A).unwrap());
    assert!(bob.relays_to_unregister().is_empty());
}
